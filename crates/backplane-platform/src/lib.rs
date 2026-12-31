//! OS abstraction layer, platform capability descriptors, and container runtime adapters (ADR 0002).
//!
//! All operating-system branching (`#[cfg(target_os = ...)]`) in Backplane is isolated in this crate.

pub mod error;
pub mod fake;
pub mod freebsd;
pub mod fs_cleanup;
pub mod linux;
pub mod macos;
pub mod podman;
pub mod types;
pub mod windows;

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

pub use backplane_domain::{
    NodeMetricSample, OsFamily, PlatformCapabilities, RuntimeKind, SupportTier,
};
pub use error::PlatformError;
pub use fake::{
    FakeExecCall, FakeIngressConnector, FakePlatform, FakeRuntime, FakeRuntimeCall,
    FakeServiceManager,
};
pub use freebsd::FreebsdPlatform;
pub use fs_cleanup::remove_dir_all_under_root;
pub use linux::LinuxPlatform;
pub use macos::MacosPlatform;
pub use podman::PodmanRuntime;
pub use types::{
    CreateContainerSpec, ExecOutput, ExecSpec, HostFacts, IngressSpec, IngressStatus,
    PlatformPaths, RuntimeCapabilities, RuntimeContainer, RuntimeEndpoint, RuntimeVersion,
    ServiceSpec, ServiceStatus, UpdateContainerResourcesSpec, validate_create_container_spec,
    validate_exec_spec, validate_update_container_resources_spec, verify_managed_labels,
};
pub use windows::WindowsPlatform;

/// Primary platform abstraction implemented per host OS adapter.
pub trait HostPlatform: fmt::Debug + Send + Sync {
    /// Returns the static and detected platform capabilities for this host.
    fn capabilities(&self) -> PlatformCapabilities;

    /// Returns platform-conventional directories and runtime endpoint paths.
    fn paths(&self) -> &PlatformPaths;

    /// Probes host hardware capacity (CPU, memory, disk, hostname).
    ///
    /// # Errors
    /// Returns [`PlatformError`] if host inspection fails.
    fn probe(&self) -> Result<HostFacts, PlatformError>;

    /// Returns the container runtime adapter for this platform.
    fn runtime(&self) -> Arc<dyn ContainerRuntime>;

    /// Returns the host service manager adapter for this platform.
    fn service_manager(&self) -> Arc<dyn ServiceManager>;

    /// Returns the ingress connector adapter for this platform.
    fn ingress(&self) -> Arc<dyn IngressConnector>;

    /// Samples per-minute host utilization metrics if supported and due.
    ///
    /// Returns `None` on platforms without host metric sampling or when the sampling window has
    /// not yet elapsed since the previous baseline or emission.
    fn sample_metrics(&self) -> Option<NodeMetricSample> {
        None
    }
}

/// Container runtime contract (Podman REST API over a [`RuntimeEndpoint`]).
#[async_trait::async_trait]
pub trait ContainerRuntime: fmt::Debug + Send + Sync {
    /// Returns the runtime kind implemented by this adapter.
    fn kind(&self) -> RuntimeKind;

    /// Returns the configured runtime endpoint, if any.
    fn endpoint(&self) -> Option<&RuntimeEndpoint>;

    /// Returns explicit runtime capabilities supported by this adapter.
    fn capabilities(&self) -> RuntimeCapabilities;

    /// Queries the container runtime version.
    ///
    /// # Errors
    /// Returns [`PlatformError`] if the runtime is unreachable or returns malformed data.
    async fn version(&self) -> Result<RuntimeVersion, PlatformError>;

    /// Lists all containers visible to this runtime.
    ///
    /// # Errors
    /// Returns [`PlatformError`] if the runtime is unreachable or returns malformed data.
    async fn list_containers(&self) -> Result<Vec<RuntimeContainer>, PlatformError>;

    /// Inspects a single container by identifier or name.
    ///
    /// # Errors
    /// Returns [`PlatformError`] if the container is missing or the runtime fails.
    async fn inspect_container(&self, id: &str) -> Result<RuntimeContainer, PlatformError>;

    /// Creates a new Backplane-managed container and returns its runtime container identifier.
    ///
    /// Implementations must validate that `spec.command` is non-empty and serialize it explicitly
    /// as the container command rather than relying on image defaults. Implementations must also
    /// require `backplane.managed=true`, `backplane.instance-id`, and `backplane.node-id` in
    /// `spec.labels`.
    ///
    /// # Errors
    /// Returns [`PlatformError`] if validation fails or container creation is rejected.
    async fn create_container(&self, spec: &CreateContainerSpec) -> Result<String, PlatformError>;

    /// Starts a Backplane-managed container after verifying its ownership labels.
    ///
    /// Starting an already-running managed container succeeds idempotently.
    ///
    /// # Errors
    /// Returns [`PlatformError::NotFound`] if absent, [`PlatformError::UnmanagedContainer`] if
    /// ownership labels do not match `expected_instance_id`, or transport/API errors.
    async fn start_container(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
    ) -> Result<(), PlatformError>;

    /// Stops a Backplane-managed container after verifying its ownership labels.
    ///
    /// Stopping an already-stopped managed container succeeds idempotently.
    ///
    /// # Errors
    /// Returns [`PlatformError::NotFound`] if absent, [`PlatformError::UnmanagedContainer`] if
    /// ownership labels do not match `expected_instance_id`, or transport/API errors.
    async fn stop_container(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
    ) -> Result<(), PlatformError>;

    /// Restarts a Backplane-managed container after verifying its ownership labels.
    ///
    /// # Errors
    /// Returns [`PlatformError::NotFound`] if absent, [`PlatformError::UnmanagedContainer`] if
    /// ownership labels do not match `expected_instance_id`, or transport/API errors.
    async fn restart_container(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
    ) -> Result<(), PlatformError>;

    /// Removes a Backplane-managed container after verifying its ownership labels.
    ///
    /// # Errors
    /// Returns [`PlatformError::NotFound`] if absent, [`PlatformError::UnmanagedContainer`] if
    /// ownership labels do not match `expected_instance_id`, or transport/API errors.
    async fn remove_container(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
        force: bool,
    ) -> Result<(), PlatformError>;

    /// Renames a Backplane-managed container after verifying its ownership labels.
    ///
    /// # Errors
    /// Returns [`PlatformError::NotFound`] if absent, [`PlatformError::UnmanagedContainer`] if
    /// ownership labels do not match `expected_instance_id`, [`PlatformError::InvalidSpec`] if
    /// `new_name` is invalid, or transport/API errors.
    async fn rename_container(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
        new_name: &str,
    ) -> Result<(), PlatformError>;

    /// Executes a command inside a Backplane-managed container after verifying its ownership labels.
    ///
    /// Commands are passed as an explicit argv array without shell interpolation, and any stdin
    /// payload is never logged.
    ///
    /// # Errors
    /// Returns [`PlatformError::NotFound`] if absent, [`PlatformError::UnmanagedContainer`] if
    /// ownership labels do not match `expected_instance_id`, [`PlatformError::InvalidSpec`] if
    /// `spec` is invalid, or transport/API errors.
    async fn exec_in_container(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
        spec: &ExecSpec,
    ) -> Result<ExecOutput, PlatformError>;

    /// Applies live resource limit updates (`memory_bytes`, `cpus`, `pids_limit`) to a
    /// Backplane-managed container after verifying its ownership labels.
    ///
    /// Changing `shm_bytes` live is not supported by Podman and must return
    /// [`PlatformError::UnsupportedOperation`] instructing callers to recreate the container.
    ///
    /// # Errors
    /// Returns [`PlatformError::NotFound`] if absent, [`PlatformError::UnmanagedContainer`] if
    /// ownership labels do not match `expected_instance_id`, [`PlatformError::InvalidSpec`] if
    /// `spec` is invalid, [`PlatformError::UnsupportedOperation`] if `shm_bytes` is requested,
    /// or transport/API errors.
    async fn update_container_resources(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
        spec: &UpdateContainerResourcesSpec,
    ) -> Result<(), PlatformError>;
}

/// Host service supervision abstraction (`systemd`, `launchd`, Windows SCM, `rc.d`).
pub trait ServiceManager: fmt::Debug + Send + Sync {
    /// Returns the service manager name.
    fn name(&self) -> &str;

    /// Installs or updates the node agent service definition.
    ///
    /// # Errors
    /// Returns [`PlatformError`] if installation is unsupported or fails.
    fn install_agent_service(&self, spec: &ServiceSpec) -> Result<(), PlatformError>;

    /// Queries current status for a managed service unit.
    ///
    /// # Errors
    /// Returns [`PlatformError`] if status querying fails.
    fn status(&self, name: &str) -> Result<ServiceStatus, PlatformError>;

    /// Restarts a managed service unit.
    ///
    /// # Errors
    /// Returns [`PlatformError`] if restarting is unsupported or fails.
    fn restart(&self, name: &str) -> Result<(), PlatformError>;
}

/// Ingress connector abstraction (Cloudflare Tunnel in Phase 1).
pub trait IngressConnector: fmt::Debug + Send + Sync {
    /// Returns the ingress provider identifier (for example `cloudflared`).
    fn kind(&self) -> &str;

    /// Ensures the local ingress connector configuration matches `spec`.
    ///
    /// # Errors
    /// Returns [`PlatformError`] if configuration is unsupported or fails.
    fn ensure_config(&self, spec: &IngressSpec) -> Result<(), PlatformError>;

    /// Queries current connector status.
    ///
    /// # Errors
    /// Returns [`PlatformError`] if status querying fails.
    fn status(&self) -> Result<IngressStatus, PlatformError>;
}

/// Host system resource probe abstraction.
pub trait SystemProbe: fmt::Debug + Send + Sync {
    /// Collects current host hardware facts.
    ///
    /// # Errors
    /// Returns [`PlatformError`] if host inspection fails.
    fn host_facts(&self) -> Result<HostFacts, PlatformError>;
}

/// Detects the current host operating system once at startup and constructs its [`HostPlatform`].
#[must_use]
pub fn detect_platform() -> Arc<dyn HostPlatform> {
    detect_platform_with_socket(None)
}

/// Detects the current host operating system, applying an optional Podman Unix socket override.
#[must_use]
pub fn detect_platform_with_socket(socket_override: Option<PathBuf>) -> Arc<dyn HostPlatform> {
    #[cfg(target_os = "linux")]
    {
        Arc::new(LinuxPlatform::detect(socket_override))
    }

    #[cfg(target_os = "macos")]
    {
        Arc::new(MacosPlatform::detect(socket_override))
    }

    #[cfg(target_os = "windows")]
    {
        let _ = socket_override;
        Arc::new(WindowsPlatform::detect())
    }

    #[cfg(target_os = "freebsd")]
    {
        let _ = socket_override;
        Arc::new(FreebsdPlatform::detect())
    }

    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows",
        target_os = "freebsd"
    )))]
    {
        let _ = socket_override;
        Arc::new(UnsupportedHostPlatform::new())
    }
}

/// Fallback host platform for unrecognized operating systems.
#[cfg(not(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "freebsd"
)))]
#[derive(Debug, Clone)]
struct UnsupportedHostPlatform {
    paths: PlatformPaths,
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "freebsd"
)))]
impl UnsupportedHostPlatform {
    fn new() -> Self {
        Self {
            paths: PlatformPaths {
                config_dir: PathBuf::from("/etc/backplane"),
                data_dir: PathBuf::from("/var/lib/backplane"),
                state_dir: PathBuf::from("/var/lib/backplane/state"),
                runtime_dir: PathBuf::from("/tmp/backplane"),
                runtime_endpoint: None,
            },
        }
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "freebsd"
)))]
impl HostPlatform for UnsupportedHostPlatform {
    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            os: OsFamily::Unknown,
            arch: std::env::consts::ARCH.to_owned(),
            tier: SupportTier::Unsupported,
            runtime_kinds: Vec::new(),
            runtime_kind: None,
            runtime_version: None,
            service_manager: "unsupported".to_owned(),
            ingress_kind: "unsupported".to_owned(),
            supports_bot_screen: false,
            capabilities: Vec::new(),
            limitations: vec!["no platform adapter exists for this operating system".to_owned()],
        }
    }

    fn paths(&self) -> &PlatformPaths {
        &self.paths
    }

    fn probe(&self) -> Result<HostFacts, PlatformError> {
        Err(PlatformError::UnsupportedPlatform {
            os: OsFamily::Unknown,
            reason: "host platform is unsupported".to_owned(),
        })
    }

    fn runtime(&self) -> Arc<dyn ContainerRuntime> {
        Arc::new(types::UnsupportedRuntime::new(
            RuntimeKind::PodmanRemote,
            None,
            "container runtime is unsupported on this OS",
        ))
    }

    fn service_manager(&self) -> Arc<dyn ServiceManager> {
        Arc::new(types::StubServiceManager::new(
            "unsupported",
            "service management is unsupported on this OS",
        ))
    }

    fn ingress(&self) -> Arc<dyn IngressConnector> {
        Arc::new(types::StubIngressConnector::new(
            "unsupported",
            "ingress management is unsupported on this OS",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_platform_returns_valid_capabilities() {
        let platform = detect_platform();
        let caps = platform.capabilities();
        assert!(!caps.arch.is_empty());
        assert!(!caps.service_manager.is_empty());
        assert!(!caps.ingress_kind.is_empty());
    }

    #[test]
    fn all_platform_descriptors_report_expected_tiers() {
        let linux = LinuxPlatform::from_env_values(None, Some("/run/user/1000"), Some("/home/u"));
        assert_eq!(linux.capabilities().os, OsFamily::Linux);
        assert_eq!(linux.capabilities().tier, SupportTier::Tier1);

        let macos = MacosPlatform::from_home(Some("/Users/tester"), None);
        assert_eq!(macos.capabilities().os, OsFamily::Macos);
        assert_eq!(macos.capabilities().tier, SupportTier::Tier1);

        let windows = WindowsPlatform::from_dirs(
            Some(r"C:\ProgramData"),
            Some(r"C:\Users\tester\AppData\Local"),
        );
        assert_eq!(windows.capabilities().os, OsFamily::Windows);
        assert_eq!(windows.capabilities().tier, SupportTier::Tier2);
        assert!(!windows.capabilities().limitations.is_empty());

        let freebsd = FreebsdPlatform::from_home(Some("/home/tester"));
        assert_eq!(freebsd.capabilities().os, OsFamily::Freebsd);
        assert_eq!(freebsd.capabilities().tier, SupportTier::Tier2);
        assert!(!freebsd.capabilities().limitations.is_empty());
    }

    #[test]
    fn platform_adapters_and_trait_objects_implement_debug() {
        fn assert_debug_send_sync<T: fmt::Debug + Send + Sync + ?Sized>() {}

        assert_debug_send_sync::<dyn HostPlatform>();
        assert_debug_send_sync::<dyn ContainerRuntime>();
        assert_debug_send_sync::<dyn ServiceManager>();
        assert_debug_send_sync::<dyn IngressConnector>();
        assert_debug_send_sync::<dyn SystemProbe>();
        assert_debug_send_sync::<Arc<dyn HostPlatform>>();
        assert_debug_send_sync::<LinuxPlatform>();
        assert_debug_send_sync::<MacosPlatform>();
        assert_debug_send_sync::<WindowsPlatform>();
        assert_debug_send_sync::<FreebsdPlatform>();
        assert_debug_send_sync::<FakePlatform>();

        let linux = LinuxPlatform::from_env_values(None, Some("/run/user/1000"), Some("/home/u"));
        let macos = MacosPlatform::from_home(Some("/Users/tester"), None);
        let windows = WindowsPlatform::from_dirs(
            Some(r"C:\ProgramData"),
            Some(r"C:\Users\tester\AppData\Local"),
        );
        let freebsd = FreebsdPlatform::from_home(Some("/home/tester"));
        let fake = FakePlatform::with_containers(Vec::new());
        let detected = detect_platform();

        assert!(format!("{linux:?}").contains("LinuxPlatform"));
        assert!(format!("{macos:?}").contains("MacosPlatform"));
        assert!(format!("{windows:?}").contains("WindowsPlatform"));
        assert!(format!("{freebsd:?}").contains("FreebsdPlatform"));
        assert!(format!("{fake:?}").contains("FakePlatform"));
        assert!(!format!("{detected:?}").is_empty());
        assert!(!format!("{:?}", detected.runtime()).is_empty());
        assert!(!format!("{:?}", detected.service_manager()).is_empty());
        assert!(!format!("{:?}", detected.ingress()).is_empty());
    }
}
