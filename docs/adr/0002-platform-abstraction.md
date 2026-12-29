# ADR 0002 — Platform abstraction and OS support tiers

Status: accepted direction for Phase 1 design; 2026-12-29.

## Decision

Backplane has an explicit platform abstraction layer. Platform-specific behavior lives only in the `backplane-platform` crate; control-plane business rules and API never branch on `cfg!(target_os = ...)`.

Supported platforms are tiered:

- **Tier 1**: Linux (x86_64 and arm64) and macOS (Apple Silicon; Intel best effort). Full product behavior, release-gated build/tests and an integration smoke path.
- **Tier 2**: Windows (x64/arm64) and FreeBSD (amd64). Builds/checks and a defined subset of behavior; documented prerequisites and limitations; not release-gating. Tier 2 may use an external Linux runtime (WSL2, Podman machine, VM or remote Podman endpoint).
- Other OSes are unsupported unless a new adapter is added.

The tier applies to both control plane and node agent, but capabilities are negotiated per node: a macOS node is Tier 1 while using a Linux Podman machine for containers; a Windows/FreeBSD node can be Tier 2 while using a Linux VM or remote runtime.

## Why an abstraction layer

Hermes instances are Linux containers. Their host integration differs by OS:

- Linux: rootless Podman + systemd user/Quadlet; native Unix sockets; systemd user units.
- macOS: the agent is native macOS; containers run inside a Podman machine Linux VM; service supervision is launchd; volumes use the VM's file sharing.
- Windows: the agent is native Windows; containers run in WSL2 or a Podman machine; service supervision is Windows SCM (or a user process in Tier 2); endpoints are named pipes/TCP rather than Unix sockets.
- FreeBSD: native agent; Podman is not assumed native; Tier 2 uses a Linux VM or a remote Podman endpoint; service supervision is rc.d/daemon.

Putting these differences behind interfaces avoids rewriting the API, instance state machine, scheduler or OpenAPI contract for every OS.

## Layer and crate

```
backplane-domain        OS-independent product model (Node, Instance, Job, ...)
backplane-platform      HostPlatform traits, capabilities, paths, OS adapters
  ├─ linux              Tier 1: rootless Podman, systemd/Quadlet, unix sockets, cloudflared unit
  ├─ macos              Tier 1: launchd, Podman machine endpoint, Application Support paths
  ├─ windows            Tier 2: Windows SCM, WSL2/Podman machine endpoint, ProgramData paths
  ├─ freebsd            Tier 2: rc.d/daemon, remote Podman or Linux VM
  └─ fake               deterministic test doubles
backplane-agent         orchestration loop using HostPlatform + ContainerRuntime
backplane-control       API, store, OpenAPI; consumes reported capabilities, never OS cfg branches
```

Only `backplane-platform` may contain `#[cfg(target_os = ...)]` blocks. Platform selection happens once at process startup through `detect_platform() -> Arc<dyn HostPlatform>`; tests inject `FakePlatform`.

## Core interfaces

```rust
pub enum OsFamily { Linux, Macos, Windows, Freebsd, Unknown }
pub enum SupportTier { Tier1, Tier2, Unsupported }
pub enum RuntimeKind { PodmanRootless, PodmanMachine, PodmanWsl2, PodmanRemote }

pub struct PlatformCapabilities {
    pub os: OsFamily,
    pub arch: String,
    pub tier: SupportTier,
    pub runtime_kinds: Vec<RuntimeKind>,
    pub service_manager: String,
    pub ingress_kind: String,
    pub supports_bot_screen: bool, // always true when the container image runs; host display not required
}

pub trait HostPlatform: Send + Sync {
    fn capabilities(&self) -> PlatformCapabilities;
    fn paths(&self) -> &PlatformPaths;
    fn probe(&self) -> Result<HostFacts, PlatformError>;
    fn runtime(&self) -> Arc<dyn ContainerRuntime>;
    fn service_manager(&self) -> Arc<dyn ServiceManager>;
    fn ingress(&self) -> Arc<dyn IngressConnector>;
}

#[async_trait::async_trait]
pub trait ContainerRuntime: Send + Sync {
    fn kind(&self) -> RuntimeKind;
    fn capabilities(&self) -> RuntimeCapabilities;
    async fn version(&self) -> Result<RuntimeVersion, PlatformError>;
    async fn list_containers(&self) -> Result<Vec<RuntimeContainer>, PlatformError>;
    async fn inspect_container(&self, id: &str) -> Result<RuntimeContainer, PlatformError>;
    // Phase 2 adds typed lifecycle operations with explicit capability checks.
}

pub trait ServiceManager: Send + Sync {
    fn install_agent_service(&self, spec: &ServiceSpec) -> Result<(), PlatformError>;
    fn status(&self, name: &str) -> Result<ServiceStatus, PlatformError>;
    fn restart(&self, name: &str) -> Result<(), PlatformError>;
}

pub trait IngressConnector: Send + Sync {
    fn ensure_config(&self, spec: &IngressSpec) -> Result<(), PlatformError>;
    fn status(&self) -> Result<IngressStatus, PlatformError>;
}

pub trait SystemProbe: Send + Sync {
    fn host_facts(&self) -> Result<HostFacts, PlatformError>;
}
```

The concrete Podman endpoint is abstracted as `RuntimeEndpoint`:

```rust
pub enum RuntimeEndpoint {
    UnixSocket(PathBuf),          // Linux rootless Podman
    NamedPipe(String),            // Windows named pipe
    TcpTls { host: String, port: u16 },
    Ssh { target: String },       // optional remote Podman
}
```

`ContainerRuntime` implementations speak Podman's REST API; the transport difference is isolated in the endpoint adapter. The agent never shells out to `podman` for lifecycle operations once the REST endpoint is configured. `RuntimeCapabilities` makes optional support explicit (list/inspect/start/stop/remove/logs/quotas/volumes); the scheduler only places an instance on a node whose capabilities satisfy the instance requirements.

## Platform matrix

### Linux — Tier 1

- Runtime: rootless Podman (`podman.sock` under `$XDG_RUNTIME_DIR/podman/` or configured path).
- Service supervision: systemd user units; enable lingering for the service account; Quadlet files for instance units.
- Ingress: cloudflared binary managed by systemd (system or user unit as configured).
- Paths: XDG config/data/state; `/run/user/<uid>` runtime sockets.
- Integration: CI compiles/tests on Linux; a rootless Podman smoke job verifies list/inspect and heartbeat with a fake or fixture container.

### macOS — Tier 1

- Runtime: Podman machine (Linux VM) by default; agent communicates with the VM's Podman API through the machine connection. Containers remain Linux Hermes containers; Bot Screen stays inside the container, not on macOS host display.
- Service supervision: `launchd` user agents (`~/Library/LaunchAgents/`); paths under `~/Library/Application Support/Backplane`, `~/Library/Logs/Backplane`.
- Ingress: cloudflared managed as a launchd agent.
- Host facts distinguish physical host CPU/memory from the Podman machine VM limits; instance scheduling uses both `host` and `runtime` capacity.
- Release gate: macOS build/unit tests in CI plus a documented smoke checklist on a real Mac (Podman machine installed, `podman machine inspect`, start/stop agent). CI may not run nested virtualization; the smoke checklist is required before Tier 1 sign-off.

### Windows — Tier 2

- Runtime: Podman machine via WSL2 (preferred) or a remote Podman endpoint; Linux containers only, no Windows containers.
- Service supervision: Windows Service (SCM) for the agent/control plane; optional user-process mode documented as experimental.
- Ingress: cloudflared Windows service/scheduled task managed via the service abstraction.
- Paths: `%ProgramData%\Backplane` for system data, `%LOCALAPPDATA%\Backplane` for per-user data; named pipes/TCP TLS endpoints.
- Limitations: WSL2/virtualization requirement, file permission/volume mapping differences, no native systemd; Tier 2 features limited to node heartbeat, discovery, and later basic lifecycle. No release gate until promoted.

### FreeBSD — Tier 2

- Runtime: Podman is not assumed native; use a Linux VM (bhyve/qemu) running Podman or a remote Podman endpoint; adapter reports `PodmanRemote`/`PodmanMachine` capability.
- Service supervision: rc.d/daemon(8) or user rc script.
- Ingress: cloudflared rc.d service.
- Paths: `/var/db/backplane` (system), `~/.config/backplane` (user).
- Limitations: Linux container runtime external; no native Podman promise; best-effort adapter; no release gate.

### Control plane

The control-plane binary is OS-independent (axum, SQLite, embedded web assets). It can run on Linux/macOS Tier 1 and on Windows/FreeBSD Tier 2 through the same `ServiceManager` and `PlatformPaths` abstractions. It never imports an OS-specific path or service API outside `backplane-platform`.

## Capability reporting

Heartbeat includes a `platform` block: `os`, `arch`, `tier`, `runtime_kind`, `runtime_version`, `service_manager`, `ingress_kind`, `capabilities` (list), `limitations` (list). The control plane stores this with the node and exposes it in `GET /api/v1/fleet`; the UI shows tier and limitations. Scheduling (Phase 3) matches `InstanceRequirements` against reported capabilities; unsupported combinations fail closed with an actionable error, never fall through to a Linux-only path.

## Testing strategy

- `backplane-platform` unit tests run everywhere with `FakePlatform`/`FakeRuntime`; no OS side effects.
- Tier 1 Linux: CI build, unit tests, rootless Podman fixture test; integration smoke documented.
- Tier 1 macOS: CI build/unit tests; real-machine smoke checklist (launchd, Podman machine, paths, cloudflared) recorded for release.
- Tier 2 Windows/FreeBSD: compile/check where targets/toolchains exist; unit tests for capability/path mapping; no release gate; limitations documented in README/UI.
- No business logic test may depend on host OS; OS adapters are tested through fakes and platform-specific small unit tests.

## Phase 1 scope

Phase 1 implements the abstraction crate with all traits, capability types, `FakePlatform` and the **Linux Tier 1 adapter** (Podman rootless/socket discovery, system paths, host probe); macOS paths/service detection is stubbed behind traits, and Windows/FreeBSD adapters return `SupportTier::Tier2`/`Unsupported` capability descriptors without claiming functionality. The agent consumes `HostPlatform`/`ContainerRuntime`; the control plane stores and returns `platform` in heartbeat/fleet. Full macOS/Windows/FreeBSD adapters are Phase 3 work with their own acceptance plans.
