//! Tier 1 Linux platform adapter (rootless Podman, XDG paths, `/proc` host probe, host metrics, systemd user metadata).

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use backplane_domain::chrono::Utc;
use backplane_domain::{
    NodeDisk, NodeGpu, NodeGpuMetric, NodeHardware, NodeMetricSample, OsFamily,
    PlatformCapabilities, RuntimeKind, SupportTier,
};

use crate::error::PlatformError;
use crate::podman::PodmanRuntime;
use crate::types::{
    HostFacts, PlatformPaths, RuntimeEndpoint, StubIngressConnector, StubServiceManager,
    default_cpu_count,
};
use crate::{ContainerRuntime, HostPlatform, IngressConnector, ServiceManager, SystemProbe};

const METRIC_SAMPLE_INTERVAL: Duration = Duration::from_secs(60);
const BYTES_PER_KIB: u64 = 1024;
const BYTES_PER_MIB: u64 = 1024 * 1024;

/// Cached static GPU discovery output shared across probes and metric samples.
#[derive(Debug, Clone, Default)]
struct DiscoveredGpus {
    gpus: Vec<NodeGpu>,
    /// Maps each `nvidia-smi` GPU index to the 0-based index in [`Self::gpus`].
    nvidia_index_map: BTreeMap<u32, u32>,
}

/// Cumulative CPU jiffies parsed from the aggregate `cpu` line in `/proc/stat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuTimes {
    /// Combined idle ticks (`idle + iowait`).
    pub idle: u64,
    /// Sum of the standard 8 Linux CPU accounting fields (`user..=steal`).
    pub total: u64,
}

/// Selected memory and swap counters parsed from `/proc/meminfo` (in bytes).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemInfo {
    /// Total physical RAM in bytes (`MemTotal`).
    pub mem_total_bytes: Option<u64>,
    /// Available physical RAM in bytes (`MemAvailable`).
    pub mem_available_bytes: Option<u64>,
    /// Free physical RAM in bytes (`MemFree`).
    pub mem_free_bytes: Option<u64>,
    /// Total swap space in bytes (`SwapTotal`).
    pub swap_total_bytes: Option<u64>,
    /// Free swap space in bytes (`SwapFree`).
    pub swap_free_bytes: Option<u64>,
}

/// Static GPU record parsed from `nvidia-smi --query-gpu=index,name,memory.total,driver_version`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NvidiaStaticGpu {
    /// GPU index reported by `nvidia-smi`.
    pub nvidia_index: u32,
    /// Human-readable NVIDIA product name.
    pub name: String,
    /// Total VRAM in bytes, when reported numerically.
    pub memory_total_bytes: Option<u64>,
    /// NVIDIA driver version string, when reported.
    pub driver_version: Option<String>,
}

/// Interior state tracking the 1-minute CPU delta baseline for [`LinuxPlatform::sample_metrics`].
#[derive(Debug, Default)]
struct MetricsSampler {
    baseline: Option<(Instant, CpuTimes)>,
}

impl MetricsSampler {
    fn is_due(&self, now: Instant) -> bool {
        match self.baseline {
            None => true,
            Some((baseline_at, _)) => {
                now.saturating_duration_since(baseline_at) >= METRIC_SAMPLE_INTERVAL
            }
        }
    }

    fn record_and_compute(&mut self, now: Instant, current: CpuTimes) -> Option<f64> {
        match self.baseline {
            None => {
                self.baseline = Some((now, current));
                None
            }
            Some((baseline_at, previous)) => {
                if now.saturating_duration_since(baseline_at) < METRIC_SAMPLE_INTERVAL {
                    return None;
                }
                let cpu_percent = compute_cpu_percent(previous, current);
                self.baseline = Some((now, current));
                Some(cpu_percent)
            }
        }
    }
}

/// Linux Tier 1 [`HostPlatform`] adapter.
#[derive(Debug, Clone)]
pub struct LinuxPlatform {
    paths: PlatformPaths,
    arch: String,
    runtime: Arc<PodmanRuntime>,
    service_manager: Arc<dyn ServiceManager>,
    ingress: Arc<dyn IngressConnector>,
    gpu_discovery: Arc<OnceLock<DiscoveredGpus>>,
    metrics_state: Arc<Mutex<MetricsSampler>>,
}

impl LinuxPlatform {
    /// Detects Linux XDG paths and rootless Podman Unix socket from the process environment.
    #[must_use]
    pub fn detect(socket_override: Option<PathBuf>) -> Self {
        let env_socket = std::env::var_os("BACKPLANE_PODMAN_SOCKET").map(PathBuf::from);
        let xdg_runtime = std::env::var("XDG_RUNTIME_DIR").ok();
        let home = std::env::var("HOME").ok();
        let uid = read_linux_uid();
        let resolved_override = socket_override.or(env_socket);
        Self::from_resolved(
            resolved_override,
            xdg_runtime.as_deref(),
            home.as_deref(),
            uid,
        )
    }

    /// Constructs a [`LinuxPlatform`] from explicit environment inputs for deterministic tests.
    #[must_use]
    pub fn from_env_values(
        socket_override: Option<PathBuf>,
        xdg_runtime_dir: Option<&str>,
        home_dir: Option<&str>,
    ) -> Self {
        Self::from_resolved(socket_override, xdg_runtime_dir, home_dir, Some(1000))
    }

    fn from_resolved(
        socket_override: Option<PathBuf>,
        xdg_runtime_dir: Option<&str>,
        home_dir: Option<&str>,
        uid: Option<u32>,
    ) -> Self {
        let home = home_dir
            .filter(|h| !h.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/var/lib/backplane"));

        let config_dir = std::env::var("XDG_CONFIG_HOME")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
            .join("backplane");

        let data_dir = std::env::var("XDG_DATA_HOME")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"))
            .join("backplane");

        let state_dir = std::env::var("XDG_STATE_HOME")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/state"))
            .join("backplane");

        let runtime_dir = xdg_runtime_dir
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
            .or_else(|| uid.map(|id| PathBuf::from(format!("/run/user/{id}"))))
            .unwrap_or_else(|| PathBuf::from("/run"))
            .join("backplane");

        let socket_path = resolve_podman_socket(socket_override, xdg_runtime_dir, uid);
        let endpoint = RuntimeEndpoint::UnixSocket(socket_path);
        let runtime = Arc::new(PodmanRuntime::new(
            endpoint.clone(),
            RuntimeKind::PodmanRootless,
        ));

        let paths = PlatformPaths {
            config_dir,
            data_dir,
            state_dir,
            runtime_dir,
            runtime_endpoint: Some(endpoint),
        };

        Self {
            paths,
            arch: std::env::consts::ARCH.to_owned(),
            runtime,
            service_manager: Arc::new(StubServiceManager::new(
                "systemd-user",
                "systemd D-Bus service mutations are scheduled for Phase 2",
            )),
            ingress: Arc::new(StubIngressConnector::new(
                "cloudflared",
                "cloudflared route configuration is scheduled for Phase 2",
            )),
            gpu_discovery: Arc::new(OnceLock::new()),
            metrics_state: Arc::new(Mutex::new(MetricsSampler::default())),
        }
    }

    fn cached_gpus(&self) -> &DiscoveredGpus {
        self.gpu_discovery.get_or_init(discover_linux_gpus)
    }
}

impl HostPlatform for LinuxPlatform {
    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            os: OsFamily::Linux,
            arch: self.arch.clone(),
            tier: SupportTier::Tier1,
            runtime_kinds: vec![RuntimeKind::PodmanRootless],
            runtime_kind: Some(RuntimeKind::PodmanRootless),
            runtime_version: None,
            service_manager: "systemd-user".to_owned(),
            ingress_kind: "cloudflared".to_owned(),
            supports_bot_screen: true,
            capabilities: vec![
                "rootless_podman".to_owned(),
                "unix_socket_api".to_owned(),
                "systemd_user".to_owned(),
                "quadlet".to_owned(),
                "container_discovery".to_owned(),
                "container_lifecycle".to_owned(),
            ],
            limitations: Vec::new(),
        }
    }

    fn paths(&self) -> &PlatformPaths {
        &self.paths
    }

    fn probe(&self) -> Result<HostFacts, PlatformError> {
        let gpus = self.cached_gpus().gpus.clone();
        LinuxSystemProbe.host_facts_with_gpus(gpus)
    }

    fn runtime(&self) -> Arc<dyn ContainerRuntime> {
        self.runtime.clone()
    }

    fn service_manager(&self) -> Arc<dyn ServiceManager> {
        self.service_manager.clone()
    }

    fn ingress(&self) -> Arc<dyn IngressConnector> {
        self.ingress.clone()
    }

    fn sample_metrics(&self) -> Option<NodeMetricSample> {
        let now_mono = Instant::now();
        {
            let guard = self.metrics_state.lock().ok()?;
            if !guard.is_due(now_mono) {
                return None;
            }
        }

        let current_cpu = read_proc_stat()?;
        let cpu_percent = {
            let mut guard = self.metrics_state.lock().ok()?;
            guard.record_and_compute(now_mono, current_cpu)?
        };

        let sampled_at = Utc::now();
        let load1 = std::fs::read_to_string("/proc/loadavg")
            .ok()
            .and_then(|content| parse_loadavg(&content))
            .unwrap_or(0.0);

        let mem = std::fs::read_to_string("/proc/meminfo")
            .ok()
            .map(|content| parse_meminfo(&content))
            .unwrap_or_default();
        let memory_total_bytes = mem.mem_total_bytes.unwrap_or(0);
        let memory_available = mem
            .mem_available_bytes
            .or(mem.mem_free_bytes)
            .unwrap_or(memory_total_bytes);
        let memory_used_bytes = memory_total_bytes.saturating_sub(memory_available);

        let swap_total_bytes = mem.swap_total_bytes.unwrap_or(0);
        let swap_free = mem.swap_free_bytes.unwrap_or(swap_total_bytes);
        let swap_used_bytes = swap_total_bytes.saturating_sub(swap_free);

        let disks = probe_df_disks();
        let (disk_used_bytes, disk_total_bytes) =
            disks.iter().fold((0u64, 0u64), |(used, total), disk| {
                let d_used = disk.total_bytes.saturating_sub(disk.available_bytes);
                (
                    used.saturating_add(d_used),
                    total.saturating_add(disk.total_bytes),
                )
            });

        let gpus = probe_nvidia_smi_metrics(&self.cached_gpus().nvidia_index_map);

        Some(NodeMetricSample {
            sampled_at,
            cpu_percent,
            load1,
            memory_used_bytes,
            memory_total_bytes,
            swap_used_bytes,
            swap_total_bytes,
            disk_used_bytes,
            disk_total_bytes,
            gpus,
        })
    }
}

/// Linux `/proc`-backed [`SystemProbe`] implementation with safe fallbacks.
#[derive(Debug, Default, Clone, Copy)]
pub struct LinuxSystemProbe;

impl LinuxSystemProbe {
    fn host_facts_with_gpus(&self, gpus: Vec<NodeGpu>) -> Result<HostFacts, PlatformError> {
        let hostname = std::fs::read_to_string("/etc/hostname")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .or_else(|| std::env::var("HOSTNAME").ok().filter(|s| !s.is_empty()))
            .unwrap_or_else(|| "linux-host".to_owned());

        let mem = std::fs::read_to_string("/proc/meminfo")
            .ok()
            .map(|content| parse_meminfo(&content))
            .unwrap_or_default();
        let memory_total_bytes = mem.mem_total_bytes.unwrap_or(0);

        let cpuinfo = std::fs::read_to_string("/proc/cpuinfo").ok();
        let cpu_model = cpuinfo.as_deref().and_then(parse_cpuinfo_model);
        let physical_cores = cpuinfo.as_deref().and_then(parse_cpuinfo_physical_cores);

        let kernel_version = std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());

        let os_pretty_name = std::fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|content| parse_os_release_pretty_name(&content));

        let disks = probe_df_disks();
        let disk_available_bytes = disks
            .iter()
            .find(|d| d.mount == "/")
            .or_else(|| disks.first())
            .map(|d| d.available_bytes);

        let hardware = NodeHardware {
            cpu_model,
            physical_cores,
            kernel_version,
            os_pretty_name,
            swap_total_bytes: mem.swap_total_bytes,
            disks,
            gpus,
        };

        Ok(HostFacts {
            hostname,
            cpu_count: default_cpu_count(),
            memory_total_bytes,
            disk_available_bytes,
            hardware,
        })
    }
}

impl SystemProbe for LinuxSystemProbe {
    fn host_facts(&self) -> Result<HostFacts, PlatformError> {
        let discovered = discover_linux_gpus();
        self.host_facts_with_gpus(discovered.gpus)
    }
}

/// Resolves the rootless Podman socket path using explicit override, `XDG_RUNTIME_DIR`, or UID fallback.
#[must_use]
pub fn resolve_podman_socket(
    socket_override: Option<PathBuf>,
    xdg_runtime_dir: Option<&str>,
    uid: Option<u32>,
) -> PathBuf {
    if let Some(path) = socket_override.filter(|p| !p.as_os_str().is_empty()) {
        return path;
    }
    if let Some(xdg) = xdg_runtime_dir.filter(|v| !v.trim().is_empty()) {
        return PathBuf::from(xdg).join("podman/podman.sock");
    }
    if let Some(uid_value) = uid {
        return PathBuf::from(format!("/run/user/{uid_value}/podman/podman.sock"));
    }
    PathBuf::from("/run/podman/podman.sock")
}

/// Parses memory and swap fields in bytes from Linux `/proc/meminfo` text.
#[must_use]
pub fn parse_meminfo(meminfo: &str) -> MemInfo {
    let mut info = MemInfo::default();
    for line in meminfo.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let Some(kb) = rest
            .split_whitespace()
            .next()
            .and_then(|s| s.parse::<u64>().ok())
        else {
            continue;
        };
        let bytes = kb.saturating_mul(BYTES_PER_KIB);
        match key.trim() {
            "MemTotal" => info.mem_total_bytes = Some(bytes),
            "MemAvailable" => info.mem_available_bytes = Some(bytes),
            "MemFree" => info.mem_free_bytes = Some(bytes),
            "SwapTotal" => info.swap_total_bytes = Some(bytes),
            "SwapFree" => info.swap_free_bytes = Some(bytes),
            _ => {}
        }
    }
    info
}

/// Parses `MemTotal` in bytes from Linux `/proc/meminfo` text.
#[must_use]
pub fn parse_meminfo_total_bytes(meminfo: &str) -> Option<u64> {
    parse_meminfo(meminfo).mem_total_bytes
}

/// Parses aggregate CPU ticks from the first `cpu ` line in `/proc/stat`.
#[must_use]
pub fn parse_proc_stat(stat_text: &str) -> Option<CpuTimes> {
    let cpu_line = stat_text.lines().find(|line| line.starts_with("cpu "))?;
    let mut nums = cpu_line
        .split_whitespace()
        .skip(1)
        .take(8)
        .map(str::parse::<u64>);

    let user = nums.next()?.ok()?;
    let nice = nums.next()?.ok()?;
    let system = nums.next()?.ok()?;
    let idle_raw = nums.next()?.ok()?;
    let iowait = nums.next().transpose().ok()?.unwrap_or(0);
    let irq = nums.next().transpose().ok()?.unwrap_or(0);
    let softirq = nums.next().transpose().ok()?.unwrap_or(0);
    let steal = nums.next().transpose().ok()?.unwrap_or(0);

    let idle = idle_raw.saturating_add(iowait);
    let total = user
        .saturating_add(nice)
        .saturating_add(system)
        .saturating_add(idle_raw)
        .saturating_add(iowait)
        .saturating_add(irq)
        .saturating_add(softirq)
        .saturating_add(steal);

    Some(CpuTimes { idle, total })
}

/// Computes host CPU utilization percentage (`0.0..=100.0`) from two `/proc/stat` snapshots.
#[must_use]
pub fn compute_cpu_percent(previous: CpuTimes, current: CpuTimes) -> f64 {
    let delta_total = current.total.saturating_sub(previous.total);
    if delta_total == 0 {
        return 0.0;
    }
    let delta_idle = current.idle.saturating_sub(previous.idle).min(delta_total);
    let busy_ratio = 1.0 - (delta_idle as f64 / delta_total as f64);
    (busy_ratio * 100.0).clamp(0.0, 100.0)
}

/// Parses the 1-minute load average from Linux `/proc/loadavg` text.
#[must_use]
pub fn parse_loadavg(loadavg: &str) -> Option<f64> {
    let token = loadavg.split_whitespace().next()?;
    let val: f64 = token.parse().ok()?;
    if val.is_finite() && val >= 0.0 {
        Some(val)
    } else {
        None
    }
}

/// Parses POSIX `df -B1 -P` output into sorted real mounted [`NodeDisk`] entries.
///
/// Deduplicates rows by source device so subvolume mounts (such as btrfs) are counted once,
/// preferring the `/` mount when present and otherwise keeping the first occurrence.
#[must_use]
pub fn parse_df_disks(df_output: &str) -> Vec<NodeDisk> {
    use std::collections::btree_map::Entry;

    let mut by_device: BTreeMap<&str, NodeDisk> = BTreeMap::new();

    for line in df_output.lines() {
        let Some((device, total_bytes, _used_bytes, available_bytes, mount)) =
            split_df_posix_line(line)
        else {
            continue;
        };
        if !mount.starts_with('/') || total_bytes == 0 || is_pseudo_filesystem(device) {
            continue;
        }
        match by_device.entry(device) {
            Entry::Vacant(slot) => {
                slot.insert(NodeDisk {
                    mount: mount.to_owned(),
                    device: Some(device.to_owned()),
                    total_bytes,
                    available_bytes,
                });
            }
            Entry::Occupied(mut slot) if mount == "/" && slot.get().mount != "/" => {
                *slot.get_mut() = NodeDisk {
                    mount: mount.to_owned(),
                    device: Some(device.to_owned()),
                    total_bytes,
                    available_bytes,
                };
            }
            Entry::Occupied(_) => {}
        }
    }

    let mut disks: Vec<NodeDisk> = by_device.into_values().collect();
    disks.sort_by(|a, b| a.mount.cmp(&b.mount));
    disks
}

/// Parses display/compute GPU controllers from `lspci -nn` output.
#[must_use]
pub fn parse_lspci_gpus(lspci_output: &str) -> Vec<NodeGpu> {
    const CLASS_MARKERS: [&str; 3] = [
        "VGA compatible controller",
        "3D controller",
        "Display controller",
    ];

    let mut gpus = Vec::new();
    for line in lspci_output.lines() {
        let Some(marker_pos) = CLASS_MARKERS.iter().find_map(|marker| line.find(marker)) else {
            continue;
        };
        let after_marker = &line[marker_pos..];
        let Some(colon_pos) = after_marker.find(':') else {
            continue;
        };
        let mut desc = after_marker[colon_pos + 1..].trim();
        let mut vendor: Option<String> = None;

        loop {
            let mut stripped = false;
            if let Some(without_rev) = strip_trailing_rev(desc) {
                desc = without_rev;
                stripped = true;
            }
            if let Some((without_pci, pci_vendor)) = strip_trailing_pci_id(desc) {
                if vendor.is_none() {
                    vendor = pci_vendor.map(str::to_owned);
                }
                desc = without_pci;
                stripped = true;
            }
            if !stripped {
                break;
            }
        }

        let name = desc.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() {
            continue;
        }

        let index = u32::try_from(gpus.len()).unwrap_or(0);
        gpus.push(NodeGpu {
            index,
            name,
            vendor,
            memory_total_bytes: None,
            driver_version: None,
        });
    }
    gpus
}

/// Parses static GPU facts from `nvidia-smi --query-gpu=index,name,memory.total,driver_version --format=csv,noheader,nounits`.
#[must_use]
pub fn parse_nvidia_smi_static(csv_output: &str) -> Vec<NvidiaStaticGpu> {
    let mut result = Vec::new();
    for line in csv_output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parts: Vec<&str> = trimmed.split(',').collect();
        if parts.len() < 4 {
            continue;
        }
        let Ok(nvidia_index) = parts[0].trim().parse::<u32>() else {
            continue;
        };
        let driver_raw = parts[parts.len() - 1].trim();
        let mem_raw = parts[parts.len() - 2].trim();
        let name = parts[1..parts.len() - 2]
            .join(",")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if name.is_empty() {
            continue;
        }

        result.push(NvidiaStaticGpu {
            nvidia_index,
            name,
            memory_total_bytes: parse_optional_mib_to_bytes(mem_raw),
            driver_version: parse_optional_text(driver_raw),
        });
    }
    result
}

/// Parses per-GPU utilization, memory, and temperature samples from
/// `nvidia-smi --query-gpu=index,utilization.gpu,memory.used,memory.total,temperature.gpu --format=csv,noheader,nounits`.
#[must_use]
pub fn parse_nvidia_smi_metrics(
    csv_output: &str,
    nvidia_index_map: &BTreeMap<u32, u32>,
) -> Vec<NodeGpuMetric> {
    let mut metrics = Vec::new();
    for line in csv_output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parts: Vec<&str> = trimmed.split(',').collect();
        if parts.len() < 5 {
            continue;
        }
        let Ok(nvidia_index) = parts[0].trim().parse::<u32>() else {
            continue;
        };
        let index = nvidia_index_map
            .get(&nvidia_index)
            .copied()
            .unwrap_or(nvidia_index);

        metrics.push(NodeGpuMetric {
            index,
            utilization_percent: parse_optional_f64(parts[1]).map(|v| v.clamp(0.0, 100.0)),
            memory_used_bytes: parse_optional_mib_to_bytes(parts[2]),
            memory_total_bytes: parse_optional_mib_to_bytes(parts[3]),
            temperature_c: parse_optional_f64(parts[4]),
        });
    }
    metrics.sort_by_key(|gpu| gpu.index);
    metrics
}

/// Parses the real UID from Linux `/proc/self/status` text without `unsafe` or `libc`.
#[must_use]
pub fn parse_proc_status_uid(status_text: &str) -> Option<u32> {
    for line in status_text.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            let uid_str = rest.split_whitespace().next()?;
            return uid_str.parse().ok();
        }
    }
    None
}

fn read_linux_uid() -> Option<u32> {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|content| parse_proc_status_uid(&content))
}

fn read_proc_stat() -> Option<CpuTimes> {
    std::fs::read_to_string("/proc/stat")
        .ok()
        .and_then(|content| parse_proc_stat(&content))
}

fn parse_cpuinfo_model(cpuinfo: &str) -> Option<String> {
    for target_key in ["model name", "Hardware", "Processor"] {
        for line in cpuinfo.lines() {
            let Some((key, val)) = line.split_once(':') else {
                continue;
            };
            if key.trim() == target_key {
                let value = val.trim();
                if !value.is_empty() {
                    return Some(value.to_owned());
                }
            }
        }
    }
    None
}

fn parse_cpuinfo_physical_cores(cpuinfo: &str) -> Option<u32> {
    let mut pairs: HashSet<(u32, u32)> = HashSet::new();
    let mut physical_id: Option<u32> = None;
    let mut core_id: Option<u32> = None;

    for line in cpuinfo.lines() {
        if line.trim().is_empty() {
            if let (Some(p), Some(c)) = (physical_id.take(), core_id.take()) {
                pairs.insert((p, c));
            }
            continue;
        }
        let Some((key, val)) = line.split_once(':') else {
            continue;
        };
        match key.trim() {
            "physical id" => physical_id = val.trim().parse::<u32>().ok(),
            "core id" => core_id = val.trim().parse::<u32>().ok(),
            _ => {}
        }
    }
    if let (Some(p), Some(c)) = (physical_id, core_id) {
        pairs.insert((p, c));
    }

    if pairs.is_empty() {
        None
    } else {
        u32::try_from(pairs.len()).ok()
    }
}

fn parse_os_release_pretty_name(content: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("PRETTY_NAME=") else {
            continue;
        };
        let value = rest.trim();
        let unquoted = value
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| value.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
            .unwrap_or(value)
            .trim();
        if !unquoted.is_empty() {
            return Some(unquoted.to_owned());
        }
    }
    None
}

fn split_df_posix_line(line: &str) -> Option<(&str, u64, u64, u64, &str)> {
    let mut rest = line.trim_start();
    let mut next_token = || -> Option<&str> {
        rest = rest.trim_start();
        if rest.is_empty() {
            return None;
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let tok = &rest[..end];
        rest = &rest[end..];
        Some(tok)
    };

    let device = next_token()?;
    if device == "Filesystem" {
        return None;
    }
    let total_str = next_token()?;
    let used_str = next_token()?;
    let avail_str = next_token()?;
    let _capacity = next_token()?;
    let mount = rest.trim();
    if mount.is_empty() {
        return None;
    }

    let total_bytes = total_str.parse::<u64>().ok()?;
    let used_bytes = used_str.parse::<u64>().ok()?;
    let available_bytes = avail_str.parse::<u64>().ok()?;
    Some((device, total_bytes, used_bytes, available_bytes, mount))
}

fn is_pseudo_filesystem(device: &str) -> bool {
    matches!(
        device,
        "proc"
            | "sysfs"
            | "devtmpfs"
            | "tmpfs"
            | "overlay"
            | "efivarfs"
            | "squashfs"
            | "udev"
            | "none"
            | "cgroup"
            | "cgroup2"
            | "mqueue"
            | "hugetlbfs"
            | "debugfs"
            | "tracefs"
            | "securityfs"
            | "fusectl"
            | "configfs"
            | "pstore"
            | "bpf"
            | "autofs"
            | "ramfs"
            | "nsfs"
            | "shm"
    )
}

fn strip_trailing_rev(text: &str) -> Option<&str> {
    let trimmed = text.trim_end();
    if !trimmed.ends_with(')') {
        return None;
    }
    let open = trimmed.rfind('(')?;
    if trimmed[open..].starts_with("(rev ") {
        Some(trimmed[..open].trim_end())
    } else {
        None
    }
}

fn strip_trailing_pci_id(text: &str) -> Option<(&str, Option<&'static str>)> {
    let trimmed = text.trim_end();
    if !trimmed.ends_with(']') {
        return None;
    }
    let open = trimmed.rfind('[')?;
    let inner = &trimmed[open + 1..trimmed.len() - 1];
    let bytes = inner.as_bytes();
    if bytes.len() != 9 || bytes[4] != b':' {
        return None;
    }
    if !bytes[..4].iter().all(u8::is_ascii_hexdigit)
        || !bytes[5..].iter().all(u8::is_ascii_hexdigit)
    {
        return None;
    }
    let vendor_hex = inner[..4].to_ascii_lowercase();
    let vendor = match vendor_hex.as_str() {
        "10de" => Some("NVIDIA"),
        "1002" => Some("AMD"),
        "8086" => Some("Intel"),
        _ => None,
    };
    Some((trimmed[..open].trim_end(), vendor))
}

fn parse_optional_text(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("n/a")
        || trimmed.eq_ignore_ascii_case("[n/a]")
        || trimmed.eq_ignore_ascii_case("[not supported]")
    {
        return None;
    }
    Some(trimmed.to_owned())
}

fn parse_optional_f64(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('[') || trimmed.eq_ignore_ascii_case("n/a") {
        return None;
    }
    let token = trimmed
        .split_whitespace()
        .next()?
        .trim_end_matches(['%', 'C', 'c', '°']);
    let value: f64 = token.parse().ok()?;
    if value.is_finite() { Some(value) } else { None }
}

fn parse_optional_mib_to_bytes(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('[') || trimmed.eq_ignore_ascii_case("n/a") {
        return None;
    }
    let token = trimmed
        .split_whitespace()
        .next()?
        .trim_end_matches(|c: char| c.is_ascii_alphabetic());
    if token.is_empty() {
        return None;
    }
    if let Ok(mib) = token.parse::<u64>() {
        return Some(mib.saturating_mul(BYTES_PER_MIB));
    }
    let mib_f: f64 = token.parse().ok()?;
    if mib_f.is_finite() && mib_f >= 0.0 {
        let bytes = (mib_f * BYTES_PER_MIB as f64).round();
        if bytes.is_finite() && bytes >= 0.0 && bytes <= u64::MAX as f64 {
            return Some(bytes as u64);
        }
    }
    None
}

fn merge_discovered_gpus(mut lspci: Vec<NodeGpu>, nvidia: Vec<NvidiaStaticGpu>) -> DiscoveredGpus {
    let nvidia_positions: Vec<usize> = lspci
        .iter()
        .enumerate()
        .filter_map(|(idx, gpu)| {
            if gpu.vendor.as_deref() == Some("NVIDIA") {
                Some(idx)
            } else {
                None
            }
        })
        .collect();

    let mut nvidia_index_map = BTreeMap::new();
    for (pos, nv) in nvidia.into_iter().enumerate() {
        if let Some(&hw_idx) = nvidia_positions.get(pos) {
            lspci[hw_idx].name = nv.name;
            lspci[hw_idx].vendor = Some("NVIDIA".to_owned());
            lspci[hw_idx].memory_total_bytes = nv.memory_total_bytes;
            lspci[hw_idx].driver_version = nv.driver_version;
            if let Ok(hw_u32) = u32::try_from(hw_idx) {
                nvidia_index_map.insert(nv.nvidia_index, hw_u32);
            }
        } else {
            let hw_u32 = u32::try_from(lspci.len()).unwrap_or(0);
            lspci.push(NodeGpu {
                index: hw_u32,
                name: nv.name,
                vendor: Some("NVIDIA".to_owned()),
                memory_total_bytes: nv.memory_total_bytes,
                driver_version: nv.driver_version,
            });
            nvidia_index_map.insert(nv.nvidia_index, hw_u32);
        }
    }

    for (idx, gpu) in lspci.iter_mut().enumerate() {
        gpu.index = u32::try_from(idx).unwrap_or(0);
    }

    DiscoveredGpus {
        gpus: lspci,
        nvidia_index_map,
    }
}

fn run_command_stdout(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

fn probe_df_disks() -> Vec<NodeDisk> {
    let Some(stdout) = run_command_stdout(
        "df",
        &[
            "-B1", "-P", "-x", "tmpfs", "-x", "devtmpfs", "-x", "squashfs", "-x", "overlay", "-x",
            "efivarfs",
        ],
    ) else {
        return Vec::new();
    };
    parse_df_disks(&stdout)
}

fn discover_linux_gpus() -> DiscoveredGpus {
    let lspci = run_command_stdout("lspci", &["-nn"])
        .map(|out| parse_lspci_gpus(&out))
        .unwrap_or_default();
    let nvidia = run_command_stdout(
        "nvidia-smi",
        &[
            "--query-gpu=index,name,memory.total,driver_version",
            "--format=csv,noheader,nounits",
        ],
    )
    .map(|out| parse_nvidia_smi_static(&out))
    .unwrap_or_default();
    merge_discovered_gpus(lspci, nvidia)
}

fn probe_nvidia_smi_metrics(nvidia_index_map: &BTreeMap<u32, u32>) -> Vec<NodeGpuMetric> {
    let Some(stdout) = run_command_stdout(
        "nvidia-smi",
        &[
            "--query-gpu=index,utilization.gpu,memory.used,memory.total,temperature.gpu",
            "--format=csv,noheader,nounits",
        ],
    ) else {
        return Vec::new();
    };
    parse_nvidia_smi_metrics(&stdout, nvidia_index_map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_meminfo_fields_and_total_bytes() {
        let sample = "\
MemTotal:       16384000 kB
MemFree:         2000000 kB
MemAvailable:    6144000 kB
SwapTotal:       4194304 kB
SwapFree:        3145728 kB
";
        let info = parse_meminfo(sample);
        assert_eq!(info.mem_total_bytes, Some(16_384_000 * 1024));
        assert_eq!(info.mem_free_bytes, Some(2_000_000 * 1024));
        assert_eq!(info.mem_available_bytes, Some(6_144_000 * 1024));
        assert_eq!(info.swap_total_bytes, Some(4_194_304 * 1024));
        assert_eq!(info.swap_free_bytes, Some(3_145_728 * 1024));
        assert_eq!(parse_meminfo_total_bytes(sample), Some(16_384_000 * 1024));
        assert_eq!(parse_meminfo_total_bytes("MemFree: 123 kB\n"), None);
    }

    #[test]
    fn parses_proc_stat_and_computes_cpu_percent_delta() {
        let stat1 = "\
cpu  1000 100 500 8000 400 0 0 0 50 10
cpu0 500 50 250 4000 200 0 0 0 25 5
";
        let stat2 = "\
cpu  1250 100 600 8600 450 0 0 0 50 10
cpu0 625 50 300 4300 225 0 0 0 25 5
";
        let t1 = parse_proc_stat(stat1).expect("parse stat1");
        let t2 = parse_proc_stat(stat2).expect("parse stat2");
        assert_eq!(t1.idle, 8400);
        assert_eq!(t1.total, 10_000);
        assert_eq!(t2.idle, 9050);
        assert_eq!(t2.total, 11_000);

        // delta_total = 1000, delta_idle = 650 => busy = 35%
        let pct = compute_cpu_percent(t1, t2);
        assert!((pct - 35.0).abs() < 1e-6, "expected 35.0%, got {pct}");

        // Equal snapshots yield 0% without NaN.
        assert_eq!(compute_cpu_percent(t1, t1), 0.0);
    }

    #[test]
    fn parses_loadavg_cpuinfo_and_os_release() {
        assert_eq!(parse_loadavg("1.42 0.98 0.75 2/412 12345\n"), Some(1.42));
        assert_eq!(parse_loadavg("invalid"), None);

        let cpuinfo = "\
processor\t: 0
model name\t: AMD Ryzen 9 7950X 16-Core Processor
physical id\t: 0
core id\t\t: 0

processor\t: 1
model name\t: AMD Ryzen 9 7950X 16-Core Processor
physical id\t: 0
core id\t\t: 0

processor\t: 2
model name\t: AMD Ryzen 9 7950X 16-Core Processor
physical id\t: 0
core id\t\t: 1
";
        assert_eq!(
            parse_cpuinfo_model(cpuinfo).as_deref(),
            Some("AMD Ryzen 9 7950X 16-Core Processor")
        );
        assert_eq!(parse_cpuinfo_physical_cores(cpuinfo), Some(2));

        let arm_cpuinfo = "processor : 0\nHardware : Raspberry Pi 5\n";
        assert_eq!(
            parse_cpuinfo_model(arm_cpuinfo).as_deref(),
            Some("Raspberry Pi 5")
        );
        assert_eq!(parse_cpuinfo_physical_cores(arm_cpuinfo), None);

        let os_release = "NAME=\"Ubuntu\"\nPRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\n";
        assert_eq!(
            parse_os_release_pretty_name(os_release).as_deref(),
            Some("Ubuntu 24.04.1 LTS")
        );
    }

    #[test]
    fn parses_df_disks_filters_pseudo_devices_and_sorts_by_mount() {
        let df_sample = "\
Filesystem     1-blocks      Used Available Capacity Mounted on
/dev/nvme0n1p2 500000000000 200000000000 280000000000 42% /
tmpfs          8000000000   1000000      7999000000   1% /run
overlay        500000000000 200000000000 280000000000 42% /var/lib/containers/storage/overlay
/dev/sda1      2000000000000 500000000000 1500000000000 25% /data
/dev/nvme0n1p1 535805952 6300000 529505952 2% /boot/efi
proc           0 0 0 - /proc
";
        let disks = parse_df_disks(df_sample);
        assert_eq!(disks.len(), 3);
        assert_eq!(disks[0].mount, "/");
        assert_eq!(disks[0].device.as_deref(), Some("/dev/nvme0n1p2"));
        assert_eq!(disks[0].total_bytes, 500_000_000_000);
        assert_eq!(disks[0].available_bytes, 280_000_000_000);
        assert_eq!(disks[1].mount, "/boot/efi");
        assert_eq!(disks[2].mount, "/data");
    }

    #[test]
    fn parses_df_disks_deduplicates_btrfs_subvolumes_by_device_preferring_root() {
        let df_sample = "\
Filesystem     1-blocks      Used Available Capacity Mounted on
/dev/nvme0n1p8 900000000000 300000000000 600000000000 34% /.snapshots
/dev/nvme0n1p8 900000000000 300000000000 600000000000 34% /opt
/dev/nvme0n1p8 900000000000 300000000000 600000000000 34% /home
/dev/nvme0n1p8 900000000000 300000000000 600000000000 34% /
/dev/nvme0n1p8 900000000000 300000000000 600000000000 34% /var
/dev/nvme0n1p1 535805952 6300000 529505952 2% /boot/efi
";
        let disks = parse_df_disks(df_sample);
        assert_eq!(disks.len(), 2);
        assert_eq!(disks[0].mount, "/");
        assert_eq!(disks[0].device.as_deref(), Some("/dev/nvme0n1p8"));
        assert_eq!(disks[0].total_bytes, 900_000_000_000);
        assert_eq!(disks[0].available_bytes, 600_000_000_000);
        assert_eq!(disks[1].mount, "/boot/efi");
        assert_eq!(disks[1].device.as_deref(), Some("/dev/nvme0n1p1"));
        assert_eq!(disks[1].total_bytes, 535_805_952);
        assert_eq!(disks[1].available_bytes, 529_505_952);

        // When a duplicate device has no `/` mount, keep the first occurrence.
        let non_root_sample = "\
Filesystem     1-blocks      Used Available Capacity Mounted on
/dev/sda1 2000000000000 500000000000 1500000000000 25% /srv/data
/dev/sda1 2000000000000 500000000000 1500000000000 25% /mnt/backup
";
        let non_root_disks = parse_df_disks(non_root_sample);
        assert_eq!(non_root_disks.len(), 1);
        assert_eq!(non_root_disks[0].mount, "/srv/data");
        assert_eq!(non_root_disks[0].device.as_deref(), Some("/dev/sda1"));
    }

    #[test]
    fn parses_lspci_and_merges_nvidia_smi_static_and_metrics() {
        let lspci_sample = "\
00:00.0 Host bridge [0600]: Intel Corporation Device [8086:4660] (rev 02)
00:02.0 VGA compatible controller [0300]: Intel Corporation AlderLake-S GT1 [8086:4680] (rev 0c)
01:00.0 VGA compatible controller [0300]: NVIDIA Corporation AD102 [GeForce RTX 4090] [10de:2684] (rev a1)
04:00.0 Display controller [0380]: Advanced Micro Devices, Inc. [AMD/ATI] Navi 21 [1002:73bf] (rev c1)
";
        let lspci_gpus = parse_lspci_gpus(lspci_sample);
        assert_eq!(lspci_gpus.len(), 3);
        assert_eq!(lspci_gpus[0].index, 0);
        assert_eq!(lspci_gpus[0].vendor.as_deref(), Some("Intel"));
        assert_eq!(lspci_gpus[0].name, "Intel Corporation AlderLake-S GT1");
        assert_eq!(lspci_gpus[1].index, 1);
        assert_eq!(lspci_gpus[1].vendor.as_deref(), Some("NVIDIA"));
        assert_eq!(
            lspci_gpus[1].name,
            "NVIDIA Corporation AD102 [GeForce RTX 4090]"
        );
        assert_eq!(lspci_gpus[2].index, 2);
        assert_eq!(lspci_gpus[2].vendor.as_deref(), Some("AMD"));

        let nvidia_static = parse_nvidia_smi_static(
            "0, NVIDIA GeForce RTX 4090, 24564, 550.54.14\n1, NVIDIA L4, [N/A], N/A\n",
        );
        assert_eq!(nvidia_static.len(), 2);
        assert_eq!(
            nvidia_static[0].memory_total_bytes,
            Some(24_564 * 1024 * 1024)
        );
        assert_eq!(
            nvidia_static[0].driver_version.as_deref(),
            Some("550.54.14")
        );
        assert_eq!(nvidia_static[1].memory_total_bytes, None);
        assert_eq!(nvidia_static[1].driver_version, None);

        let merged = merge_discovered_gpus(lspci_gpus, nvidia_static);
        assert_eq!(merged.gpus.len(), 4);
        assert_eq!(merged.gpus[1].name, "NVIDIA GeForce RTX 4090");
        assert_eq!(
            merged.gpus[1].memory_total_bytes,
            Some(24_564 * 1024 * 1024)
        );
        assert_eq!(merged.gpus[3].index, 3);
        assert_eq!(merged.gpus[3].name, "NVIDIA L4");
        assert_eq!(merged.nvidia_index_map.get(&0), Some(&1));
        assert_eq!(merged.nvidia_index_map.get(&1), Some(&3));

        let nvidia_metrics = parse_nvidia_smi_metrics(
            "0, 72 %, 8192 MiB, 24564 MiB, 64 C\n1, [N/A], 512, [Not Supported], 41\n",
            &merged.nvidia_index_map,
        );
        assert_eq!(nvidia_metrics.len(), 2);
        assert_eq!(nvidia_metrics[0].index, 1);
        assert_eq!(nvidia_metrics[0].utilization_percent, Some(72.0));
        assert_eq!(
            nvidia_metrics[0].memory_used_bytes,
            Some(8_192 * 1024 * 1024)
        );
        assert_eq!(
            nvidia_metrics[0].memory_total_bytes,
            Some(24_564 * 1024 * 1024)
        );
        assert_eq!(nvidia_metrics[0].temperature_c, Some(64.0));

        assert_eq!(nvidia_metrics[1].index, 3);
        assert_eq!(nvidia_metrics[1].utilization_percent, None);
        assert_eq!(nvidia_metrics[1].memory_used_bytes, Some(512 * 1024 * 1024));
        assert_eq!(nvidia_metrics[1].memory_total_bytes, None);
        assert_eq!(nvidia_metrics[1].temperature_c, Some(41.0));
    }

    #[test]
    fn metrics_sampler_records_baseline_and_gates_at_60_seconds() {
        let mut sampler = MetricsSampler::default();
        let t0 = Instant::now();
        let c0 = CpuTimes {
            idle: 800,
            total: 1000,
        };
        let c1 = CpuTimes {
            idle: 1300,
            total: 2000,
        };
        let c2 = CpuTimes {
            idle: 1700,
            total: 3000,
        };

        // First call records baseline only and returns None.
        assert!(sampler.is_due(t0));
        assert_eq!(sampler.record_and_compute(t0, c0), None);

        // At +59s, sampler is not due and returns None without advancing baseline.
        let t59 = t0 + Duration::from_secs(59);
        assert!(!sampler.is_due(t59));
        assert_eq!(sampler.record_and_compute(t59, c1), None);

        // At +60s, emits CPU delta from c0 -> c1 (500 idle / 1000 total => 50%) and resets baseline.
        let t60 = t0 + Duration::from_secs(60);
        assert!(sampler.is_due(t60));
        let pct1 = sampler
            .record_and_compute(t60, c1)
            .expect("emit at 60 seconds");
        assert!((pct1 - 50.0).abs() < 1e-6, "expected 50%, got {pct1}");

        // Immediately at +90s (only 30s since t60), returns None.
        let t90 = t0 + Duration::from_secs(90);
        assert!(!sampler.is_due(t90));
        assert_eq!(sampler.record_and_compute(t90, c2), None);

        // At +120s (60s since t60), emits CPU delta from c1 -> c2 (400 idle / 1000 total => 60%).
        let t120 = t0 + Duration::from_secs(120);
        assert!(sampler.is_due(t120));
        let pct2 = sampler
            .record_and_compute(t120, c2)
            .expect("emit at 120 seconds");
        assert!((pct2 - 60.0).abs() < 1e-6, "expected 60%, got {pct2}");
    }

    #[test]
    fn parses_proc_status_uid() {
        let sample = "Name:\tbackplane-agent\nUid:\t1001\t1001\t1001\t1001\n";
        assert_eq!(parse_proc_status_uid(sample), Some(1001));
        assert_eq!(parse_proc_status_uid("Name:\tfoo\n"), None);
    }

    #[test]
    fn resolves_podman_socket_precedence() {
        let custom = PathBuf::from("/custom/podman.sock");
        assert_eq!(
            resolve_podman_socket(Some(custom.clone()), Some("/run/user/1000"), Some(1000)),
            custom
        );
        assert_eq!(
            resolve_podman_socket(None, Some("/run/user/2000"), Some(1000)),
            PathBuf::from("/run/user/2000/podman/podman.sock")
        );
        assert_eq!(
            resolve_podman_socket(None, None, Some(1005)),
            PathBuf::from("/run/user/1005/podman/podman.sock")
        );
        assert_eq!(
            resolve_podman_socket(None, None, None),
            PathBuf::from("/run/podman/podman.sock")
        );
    }

    #[test]
    fn linux_platform_reports_tier1_and_endpoint() {
        let platform =
            LinuxPlatform::from_env_values(None, Some("/run/user/1000"), Some("/home/alice"));
        let caps = platform.capabilities();
        assert_eq!(caps.os, OsFamily::Linux);
        assert_eq!(caps.tier, SupportTier::Tier1);
        assert_eq!(caps.runtime_kind, Some(RuntimeKind::PodmanRootless));
        assert_eq!(caps.service_manager, "systemd-user");
        assert_eq!(
            platform.paths().runtime_endpoint,
            Some(RuntimeEndpoint::UnixSocket(PathBuf::from(
                "/run/user/1000/podman/podman.sock"
            )))
        );
    }
}
