//! Deterministic in-memory test doubles for [`crate::HostPlatform`] and [`crate::ContainerRuntime`].

use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use backplane_domain::{
    HERMES_GATEWAY_PORT, LABEL_VERSION, NodeHardware, NodeMetricSample, OsFamily,
    PlatformCapabilities, PortMapping, RuntimeKind, SupportTier,
};

use crate::error::PlatformError;
use crate::types::{
    CreateContainerSpec, ExecOutput, ExecSpec, HostFacts, IngressSpec, IngressStatus,
    PlatformPaths, RuntimeCapabilities, RuntimeContainer, RuntimeEndpoint, RuntimeVersion,
    ServiceSpec, ServiceStatus, UpdateContainerResourcesSpec, validate_create_container_spec,
    validate_exec_spec, validate_update_container_resources_spec, verify_managed_labels,
};
use crate::{ContainerRuntime, HostPlatform, IngressConnector, ServiceManager, SystemProbe};

/// Handler callback type used by [`FakeRuntime::set_exec_handler`].
pub type FakeExecHandler =
    Arc<dyn Fn(&str, &ExecSpec) -> Result<ExecOutput, PlatformError> + Send + Sync>;

/// Recorded container exec invocation observed by [`FakeRuntime`].
///
/// Stdin bytes are intentionally omitted from this struct so [`fmt::Debug`] never leaks secrets;
/// use [`FakeRuntime::exec_stdins`] in tests that explicitly assert stdin contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FakeExecCall {
    /// Container name or identifier passed to [`ContainerRuntime::exec_in_container`].
    pub target: String,
    /// Expected `backplane.instance-id` label value.
    pub expected_instance_id: String,
    /// Explicit command arguments passed to exec.
    pub cmd: Vec<String>,
    /// Optional container user passed to exec.
    pub user: Option<String>,
    /// Whether stdin bytes were supplied to exec.
    pub has_stdin: bool,
}

/// Recorded mutating container lifecycle call observed by [`FakeRuntime`].
#[derive(Debug, Clone, PartialEq)]
pub enum FakeRuntimeCall {
    /// Container creation request.
    Create(Box<CreateContainerSpec>),
    /// Container start request.
    Start {
        /// Container name or identifier passed to [`ContainerRuntime::start_container`].
        target: String,
        /// Expected `backplane.instance-id` label value.
        expected_instance_id: String,
    },
    /// Container stop request.
    Stop {
        /// Container name or identifier passed to [`ContainerRuntime::stop_container`].
        target: String,
        /// Expected `backplane.instance-id` label value.
        expected_instance_id: String,
    },
    /// Container restart request.
    Restart {
        /// Container name or identifier passed to [`ContainerRuntime::restart_container`].
        target: String,
        /// Expected `backplane.instance-id` label value.
        expected_instance_id: String,
    },
    /// Container removal request.
    Remove {
        /// Container name or identifier passed to [`ContainerRuntime::remove_container`].
        target: String,
        /// Expected `backplane.instance-id` label value.
        expected_instance_id: String,
        /// Force-remove flag.
        force: bool,
    },
    /// Container rename request.
    Rename {
        /// Container name or identifier passed to [`ContainerRuntime::rename_container`].
        target: String,
        /// Expected `backplane.instance-id` label value.
        expected_instance_id: String,
        /// New container name.
        new_name: String,
    },
    /// Live container resource limit update request.
    UpdateResources {
        /// Container name or identifier passed to [`ContainerRuntime::update_container_resources`].
        target: String,
        /// Expected `backplane.instance-id` label value.
        expected_instance_id: String,
        /// Requested live resource limits.
        spec: UpdateContainerResourcesSpec,
    },
}

struct FakeRuntimeState {
    version: RuntimeVersion,
    containers: Vec<RuntimeContainer>,
    failure_message: Option<String>,
    create_failure_message: Option<String>,
    start_failure_message: Option<String>,
    start_failure_for_image: Option<(String, String)>,
    post_start_state: Option<String>,
    post_start_state_for_image: Option<(String, String)>,
    post_start_restart_count: Option<u32>,
    exec_failure_message: Option<String>,
    exec_handler: Option<FakeExecHandler>,
    update_resources_failure_message: Option<String>,
    calls: Vec<FakeRuntimeCall>,
    exec_calls: Vec<FakeExecCall>,
    exec_stdins: Vec<Option<Vec<u8>>>,
}

impl fmt::Debug for FakeRuntimeState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FakeRuntimeState")
            .field("version", &self.version)
            .field("containers", &self.containers)
            .field("failure_message", &self.failure_message)
            .field("create_failure_message", &self.create_failure_message)
            .field("start_failure_message", &self.start_failure_message)
            .field("start_failure_for_image", &self.start_failure_for_image)
            .field("post_start_state", &self.post_start_state)
            .field(
                "post_start_state_for_image",
                &self.post_start_state_for_image,
            )
            .field("post_start_restart_count", &self.post_start_restart_count)
            .field("exec_failure_message", &self.exec_failure_message)
            .field("exec_handler_configured", &self.exec_handler.is_some())
            .field(
                "update_resources_failure_message",
                &self.update_resources_failure_message,
            )
            .field("calls", &self.calls)
            .field("exec_calls", &self.exec_calls)
            .field("exec_stdins_count", &self.exec_stdins.len())
            .finish()
    }
}

/// Deterministic in-memory [`ContainerRuntime`] for unit and integration tests.
#[derive(Debug, Clone)]
pub struct FakeRuntime {
    kind: RuntimeKind,
    endpoint: RuntimeEndpoint,
    state: Arc<Mutex<FakeRuntimeState>>,
}

impl FakeRuntime {
    /// Creates a [`FakeRuntime`] pre-populated with `version` and `containers`.
    #[must_use]
    pub fn new(version: RuntimeVersion, containers: Vec<RuntimeContainer>) -> Self {
        Self {
            kind: RuntimeKind::PodmanRootless,
            endpoint: RuntimeEndpoint::UnixSocket(PathBuf::from("/fake/podman.sock")),
            state: Arc::new(Mutex::new(FakeRuntimeState {
                version,
                containers,
                failure_message: None,
                create_failure_message: None,
                start_failure_message: None,
                start_failure_for_image: None,
                post_start_state: None,
                post_start_state_for_image: None,
                post_start_restart_count: None,
                exec_failure_message: None,
                exec_handler: None,
                update_resources_failure_message: None,
                calls: Vec::new(),
                exec_calls: Vec::new(),
                exec_stdins: Vec::new(),
            })),
        }
    }

    /// Replaces the container list returned by subsequent calls.
    pub fn set_containers(&self, containers: Vec<RuntimeContainer>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.containers = containers;
        }
    }

    /// Forces subsequent runtime calls to fail with a transport error (or clears it when `None`).
    pub fn set_failure(&self, message: Option<String>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.failure_message = message;
        }
    }

    /// Forces subsequent `create_container` calls to fail with an API error without breaking
    /// `rename_container` or `start_container` (useful for testing update rollback).
    pub fn set_create_failure(&self, message: Option<String>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.create_failure_message = message;
        }
    }

    /// Forces subsequent `start_container` calls to return an API error without breaking
    /// `create_container` or `remove_container` (useful for testing rollback).
    pub fn set_start_failure(&self, message: Option<String>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.start_failure_message = message;
        }
    }

    /// Forces `start_container` to fail only for containers whose `image` equals `image`.
    pub fn set_start_failure_for_image(&self, rule: Option<(String, String)>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.start_failure_for_image = rule;
        }
    }

    /// Overrides the container state assigned by `start_container` and `restart_container`
    /// (for example `Some("exited".to_owned())` to simulate an immediate container crash).
    pub fn set_post_start_state(&self, state: Option<String>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.post_start_state = state;
        }
    }

    /// Overrides the post-start state only for containers whose `image` equals `image`.
    pub fn set_post_start_state_for_image(&self, rule: Option<(String, String)>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.post_start_state_for_image = rule;
        }
    }

    /// Overrides the `restart_count` assigned by `start_container` and `restart_container`.
    pub fn set_post_start_restart_count(&self, restart_count: Option<u32>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.post_start_restart_count = restart_count;
        }
    }

    /// Forces subsequent `exec_in_container` calls to fail with an API error.
    pub fn set_exec_failure(&self, message: Option<String>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.exec_failure_message = message;
        }
    }

    /// Configures a custom handler callback invoked for every managed `exec_in_container` call.
    pub fn set_exec_handler<F>(&self, handler: F)
    where
        F: Fn(&str, &ExecSpec) -> Result<ExecOutput, PlatformError> + Send + Sync + 'static,
    {
        if let Ok(mut guard) = self.state.lock() {
            guard.exec_handler = Some(Arc::new(handler));
        }
    }

    /// Forces subsequent `update_container_resources` calls to fail with an API error.
    pub fn set_update_resources_failure(&self, message: Option<String>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.update_resources_failure_message = message;
        }
    }

    /// Returns a snapshot of all recorded lifecycle mutation calls.
    #[must_use]
    pub fn calls(&self) -> Vec<FakeRuntimeCall> {
        self.state
            .lock()
            .map(|guard| guard.calls.clone())
            .unwrap_or_default()
    }

    /// Returns a snapshot of all recorded `exec_in_container` calls.
    #[must_use]
    pub fn exec_calls(&self) -> Vec<FakeExecCall> {
        self.state
            .lock()
            .map(|guard| guard.exec_calls.clone())
            .unwrap_or_default()
    }

    /// Returns the raw stdin payloads captured for each recorded `exec_in_container` call.
    #[must_use]
    pub fn exec_stdins(&self) -> Vec<Option<Vec<u8>>> {
        self.state
            .lock()
            .map(|guard| guard.exec_stdins.clone())
            .unwrap_or_default()
    }
}

#[async_trait::async_trait]
impl ContainerRuntime for FakeRuntime {
    fn kind(&self) -> RuntimeKind {
        self.kind
    }

    fn endpoint(&self) -> Option<&RuntimeEndpoint> {
        Some(&self.endpoint)
    }

    fn capabilities(&self) -> RuntimeCapabilities {
        RuntimeCapabilities::podman_lifecycle()
    }

    async fn version(&self) -> Result<RuntimeVersion, PlatformError> {
        let guard = self.state.lock().map_err(|_| PlatformError::Transport {
            message: "fake runtime lock poisoned".to_owned(),
        })?;
        if let Some(message) = &guard.failure_message {
            return Err(PlatformError::Transport {
                message: message.clone(),
            });
        }
        Ok(guard.version.clone())
    }

    async fn list_containers(&self) -> Result<Vec<RuntimeContainer>, PlatformError> {
        let guard = self.state.lock().map_err(|_| PlatformError::Transport {
            message: "fake runtime lock poisoned".to_owned(),
        })?;
        if let Some(message) = &guard.failure_message {
            return Err(PlatformError::Transport {
                message: message.clone(),
            });
        }
        Ok(guard.containers.clone())
    }

    async fn inspect_container(&self, id: &str) -> Result<RuntimeContainer, PlatformError> {
        let guard = self.state.lock().map_err(|_| PlatformError::Transport {
            message: "fake runtime lock poisoned".to_owned(),
        })?;
        if let Some(message) = &guard.failure_message {
            return Err(PlatformError::Transport {
                message: message.clone(),
            });
        }
        let normalized = id.trim().trim_start_matches('/');
        guard
            .containers
            .iter()
            .find(|c| c.id == normalized || c.name.trim_start_matches('/') == normalized)
            .cloned()
            .ok_or_else(|| PlatformError::NotFound {
                resource: id.to_owned(),
            })
    }

    async fn create_container(&self, spec: &CreateContainerSpec) -> Result<String, PlatformError> {
        validate_create_container_spec(spec)?;

        let mut guard = self.state.lock().map_err(|_| PlatformError::Transport {
            message: "fake runtime lock poisoned".to_owned(),
        })?;
        if let Some(message) = &guard.failure_message {
            return Err(PlatformError::Transport {
                message: message.clone(),
            });
        }
        if let Some(message) = &guard.create_failure_message {
            return Err(PlatformError::RuntimeApiError {
                status: 500,
                message: message.clone(),
            });
        }
        if guard
            .containers
            .iter()
            .any(|c| c.name.trim_start_matches('/') == spec.name)
        {
            return Err(PlatformError::RuntimeApiError {
                status: 409,
                message: format!("container name '{}' is already in use", spec.name),
            });
        }

        let container_id = format!("fake-{}", spec.name);
        let version = spec
            .labels
            .get(LABEL_VERSION)
            .or_else(|| spec.labels.get("hermes.version"))
            .or_else(|| spec.labels.get("org.opencontainers.image.version"))
            .cloned();
        guard.containers.push(RuntimeContainer {
            id: container_id.clone(),
            name: spec.name.clone(),
            image: spec.image.clone(),
            state: "created".to_owned(),
            status_text: Some("Created".to_owned()),
            health: None,
            ports: vec![PortMapping {
                container_port: HERMES_GATEWAY_PORT,
                host_port: Some(spec.host_port),
                host_ip: Some("127.0.0.1".to_owned()),
                protocol: "tcp".to_owned(),
            }],
            labels: spec.labels.clone(),
            restart_count: None,
            version,
            image_digest: None,
            image_created_at: None,
        });
        guard
            .calls
            .push(FakeRuntimeCall::Create(Box::new(spec.clone())));

        Ok(container_id)
    }

    async fn start_container(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
    ) -> Result<(), PlatformError> {
        let mut guard = self.state.lock().map_err(|_| PlatformError::Transport {
            message: "fake runtime lock poisoned".to_owned(),
        })?;
        if let Some(message) = &guard.failure_message {
            return Err(PlatformError::Transport {
                message: message.clone(),
            });
        }
        let normalized = name_or_id.trim().trim_start_matches('/');
        let idx = guard
            .containers
            .iter()
            .position(|c| c.id == normalized || c.name.trim_start_matches('/') == normalized)
            .ok_or_else(|| PlatformError::NotFound {
                resource: name_or_id.to_owned(),
            })?;
        verify_managed_labels(&guard.containers[idx], expected_instance_id)?;
        if let Some(message) = &guard.start_failure_message {
            return Err(PlatformError::RuntimeApiError {
                status: 500,
                message: message.clone(),
            });
        }
        let image_start_failure = guard
            .start_failure_for_image
            .as_ref()
            .filter(|(fail_image, _)| guard.containers[idx].image == *fail_image)
            .map(|(_, message)| message.clone());
        if let Some(message) = image_start_failure {
            return Err(PlatformError::RuntimeApiError {
                status: 500,
                message,
            });
        }
        let image_override_state =
            guard
                .post_start_state_for_image
                .as_ref()
                .and_then(|(img, st)| {
                    if guard.containers[idx].image == *img {
                        Some(st.clone())
                    } else {
                        None
                    }
                });
        let next_state = image_override_state
            .or_else(|| guard.post_start_state.clone())
            .unwrap_or_else(|| "running".to_owned());
        let next_restarts = guard.post_start_restart_count;
        guard.containers[idx].state = next_state;
        guard.containers[idx].status_text = Some("Up 1s".to_owned());
        guard.containers[idx].restart_count = next_restarts;
        guard.calls.push(FakeRuntimeCall::Start {
            target: name_or_id.to_owned(),
            expected_instance_id: expected_instance_id.to_owned(),
        });
        Ok(())
    }

    async fn stop_container(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
    ) -> Result<(), PlatformError> {
        let mut guard = self.state.lock().map_err(|_| PlatformError::Transport {
            message: "fake runtime lock poisoned".to_owned(),
        })?;
        if let Some(message) = &guard.failure_message {
            return Err(PlatformError::Transport {
                message: message.clone(),
            });
        }
        let normalized = name_or_id.trim().trim_start_matches('/');
        let idx = guard
            .containers
            .iter()
            .position(|c| c.id == normalized || c.name.trim_start_matches('/') == normalized)
            .ok_or_else(|| PlatformError::NotFound {
                resource: name_or_id.to_owned(),
            })?;
        verify_managed_labels(&guard.containers[idx], expected_instance_id)?;
        guard.containers[idx].state = "exited".to_owned();
        guard.containers[idx].status_text = Some("Exited (0)".to_owned());
        guard.calls.push(FakeRuntimeCall::Stop {
            target: name_or_id.to_owned(),
            expected_instance_id: expected_instance_id.to_owned(),
        });
        Ok(())
    }

    async fn restart_container(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
    ) -> Result<(), PlatformError> {
        let mut guard = self.state.lock().map_err(|_| PlatformError::Transport {
            message: "fake runtime lock poisoned".to_owned(),
        })?;
        if let Some(message) = &guard.failure_message {
            return Err(PlatformError::Transport {
                message: message.clone(),
            });
        }
        let normalized = name_or_id.trim().trim_start_matches('/');
        let idx = guard
            .containers
            .iter()
            .position(|c| c.id == normalized || c.name.trim_start_matches('/') == normalized)
            .ok_or_else(|| PlatformError::NotFound {
                resource: name_or_id.to_owned(),
            })?;
        verify_managed_labels(&guard.containers[idx], expected_instance_id)?;
        let next_state = guard
            .post_start_state
            .clone()
            .unwrap_or_else(|| "running".to_owned());
        let next_restarts = guard.post_start_restart_count;
        guard.containers[idx].state = next_state;
        guard.containers[idx].status_text = Some("Up 1s (restarted)".to_owned());
        guard.containers[idx].restart_count = next_restarts;
        guard.calls.push(FakeRuntimeCall::Restart {
            target: name_or_id.to_owned(),
            expected_instance_id: expected_instance_id.to_owned(),
        });
        Ok(())
    }

    async fn remove_container(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
        force: bool,
    ) -> Result<(), PlatformError> {
        let mut guard = self.state.lock().map_err(|_| PlatformError::Transport {
            message: "fake runtime lock poisoned".to_owned(),
        })?;
        if let Some(message) = &guard.failure_message {
            return Err(PlatformError::Transport {
                message: message.clone(),
            });
        }
        let normalized = name_or_id.trim().trim_start_matches('/');
        let idx = guard
            .containers
            .iter()
            .position(|c| c.id == normalized || c.name.trim_start_matches('/') == normalized)
            .ok_or_else(|| PlatformError::NotFound {
                resource: name_or_id.to_owned(),
            })?;
        verify_managed_labels(&guard.containers[idx], expected_instance_id)?;
        guard.containers.remove(idx);
        guard.calls.push(FakeRuntimeCall::Remove {
            target: name_or_id.to_owned(),
            expected_instance_id: expected_instance_id.to_owned(),
            force,
        });
        Ok(())
    }

    async fn rename_container(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
        new_name: &str,
    ) -> Result<(), PlatformError> {
        let trimmed_new = new_name.trim();
        if trimmed_new.is_empty()
            || trimmed_new.contains('/')
            || trimmed_new.contains('?')
            || trimmed_new.contains('#')
            || trimmed_new.contains("..")
            || trimmed_new.chars().any(char::is_whitespace)
        {
            return Err(PlatformError::InvalidSpec {
                reason: format!("invalid rename target '{new_name}'"),
            });
        }

        let mut guard = self.state.lock().map_err(|_| PlatformError::Transport {
            message: "fake runtime lock poisoned".to_owned(),
        })?;
        if let Some(message) = &guard.failure_message {
            return Err(PlatformError::Transport {
                message: message.clone(),
            });
        }
        let normalized = name_or_id.trim().trim_start_matches('/');
        let idx = guard
            .containers
            .iter()
            .position(|c| c.id == normalized || c.name.trim_start_matches('/') == normalized)
            .ok_or_else(|| PlatformError::NotFound {
                resource: name_or_id.to_owned(),
            })?;
        verify_managed_labels(&guard.containers[idx], expected_instance_id)?;
        if guard
            .containers
            .iter()
            .enumerate()
            .any(|(i, c)| i != idx && c.name.trim_start_matches('/') == trimmed_new)
        {
            return Err(PlatformError::RuntimeApiError {
                status: 409,
                message: format!("container name '{trimmed_new}' is already in use"),
            });
        }
        guard.containers[idx].name = trimmed_new.to_owned();
        guard.calls.push(FakeRuntimeCall::Rename {
            target: name_or_id.to_owned(),
            expected_instance_id: expected_instance_id.to_owned(),
            new_name: trimmed_new.to_owned(),
        });
        Ok(())
    }

    async fn exec_in_container(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
        spec: &ExecSpec,
    ) -> Result<ExecOutput, PlatformError> {
        validate_exec_spec(spec)?;

        let (container_name, handler) = {
            let mut guard = self.state.lock().map_err(|_| PlatformError::Transport {
                message: "fake runtime lock poisoned".to_owned(),
            })?;
            if let Some(message) = &guard.failure_message {
                return Err(PlatformError::Transport {
                    message: message.clone(),
                });
            }
            let normalized = name_or_id.trim().trim_start_matches('/');
            let idx = guard
                .containers
                .iter()
                .position(|c| c.id == normalized || c.name.trim_start_matches('/') == normalized)
                .ok_or_else(|| PlatformError::NotFound {
                    resource: name_or_id.to_owned(),
                })?;
            verify_managed_labels(&guard.containers[idx], expected_instance_id)?;
            let cname = guard.containers[idx].name.clone();
            guard.exec_calls.push(FakeExecCall {
                target: name_or_id.to_owned(),
                expected_instance_id: expected_instance_id.to_owned(),
                cmd: spec.cmd.clone(),
                user: spec.user.clone(),
                has_stdin: spec.stdin.is_some(),
            });
            guard.exec_stdins.push(spec.stdin.clone());
            if let Some(message) = &guard.exec_failure_message {
                return Err(PlatformError::RuntimeApiError {
                    status: 500,
                    message: message.clone(),
                });
            }
            (cname, guard.exec_handler.clone())
        };

        if let Some(callback) = handler {
            return callback(&container_name, spec);
        }

        Ok(ExecOutput {
            exit_code: 0,
            stdout: String::new(),
            stderr: String::new(),
        })
    }

    async fn update_container_resources(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
        spec: &UpdateContainerResourcesSpec,
    ) -> Result<(), PlatformError> {
        validate_update_container_resources_spec(spec)?;

        let mut guard = self.state.lock().map_err(|_| PlatformError::Transport {
            message: "fake runtime lock poisoned".to_owned(),
        })?;
        if let Some(message) = &guard.failure_message {
            return Err(PlatformError::Transport {
                message: message.clone(),
            });
        }
        let normalized = name_or_id.trim().trim_start_matches('/');
        let idx = guard
            .containers
            .iter()
            .position(|c| c.id == normalized || c.name.trim_start_matches('/') == normalized)
            .ok_or_else(|| PlatformError::NotFound {
                resource: name_or_id.to_owned(),
            })?;
        verify_managed_labels(&guard.containers[idx], expected_instance_id)?;
        if spec.shm_bytes.is_some() {
            return Err(PlatformError::UnsupportedOperation {
                operation: "runtime.update_container_resources".to_owned(),
                reason: "changing shm_bytes live is not supported by Podman and requires recreating the container".to_owned(),
            });
        }
        if let Some(message) = &guard.update_resources_failure_message {
            return Err(PlatformError::RuntimeApiError {
                status: 500,
                message: message.clone(),
            });
        }
        guard.calls.push(FakeRuntimeCall::UpdateResources {
            target: name_or_id.to_owned(),
            expected_instance_id: expected_instance_id.to_owned(),
            spec: spec.clone(),
        });
        Ok(())
    }
}

/// Deterministic in-memory [`ServiceManager`].
#[derive(Debug, Clone)]
pub struct FakeServiceManager {
    name: String,
    status: ServiceStatus,
}

impl Default for FakeServiceManager {
    fn default() -> Self {
        Self {
            name: "fake-systemd".to_owned(),
            status: ServiceStatus::Running,
        }
    }
}

impl ServiceManager for FakeServiceManager {
    fn name(&self) -> &str {
        &self.name
    }

    fn install_agent_service(&self, _spec: &ServiceSpec) -> Result<(), PlatformError> {
        Ok(())
    }

    fn status(&self, _name: &str) -> Result<ServiceStatus, PlatformError> {
        Ok(self.status)
    }

    fn restart(&self, _name: &str) -> Result<(), PlatformError> {
        Ok(())
    }
}

/// Deterministic in-memory [`IngressConnector`].
#[derive(Debug, Clone)]
pub struct FakeIngressConnector {
    kind: String,
    status: IngressStatus,
}

impl Default for FakeIngressConnector {
    fn default() -> Self {
        Self {
            kind: "cloudflared".to_owned(),
            status: IngressStatus::Connected,
        }
    }
}

impl IngressConnector for FakeIngressConnector {
    fn kind(&self) -> &str {
        &self.kind
    }

    fn ensure_config(&self, _spec: &IngressSpec) -> Result<(), PlatformError> {
        Ok(())
    }

    fn status(&self) -> Result<IngressStatus, PlatformError> {
        Ok(self.status)
    }
}

/// Deterministic in-memory [`HostPlatform`] for OS-independent tests.
#[derive(Debug, Clone)]
pub struct FakePlatform {
    capabilities: PlatformCapabilities,
    paths: PlatformPaths,
    facts: HostFacts,
    metrics: Option<NodeMetricSample>,
    runtime: Arc<FakeRuntime>,
    service_manager: Arc<FakeServiceManager>,
    ingress: Arc<FakeIngressConnector>,
}

impl FakePlatform {
    /// Creates a Tier 1 Linux-like fake platform with the given runtime containers.
    #[must_use]
    pub fn with_containers(containers: Vec<RuntimeContainer>) -> Self {
        let runtime = Arc::new(FakeRuntime::new(
            RuntimeVersion {
                version: "4.9.3".to_owned(),
                api_version: Some("4.0.0".to_owned()),
                os_arch: Some("linux/amd64".to_owned()),
            },
            containers,
        ));

        Self {
            capabilities: PlatformCapabilities {
                os: OsFamily::Linux,
                arch: "x86_64".to_owned(),
                tier: SupportTier::Tier1,
                runtime_kinds: vec![RuntimeKind::PodmanRootless],
                runtime_kind: Some(RuntimeKind::PodmanRootless),
                runtime_version: Some("4.9.3".to_owned()),
                service_manager: "systemd-user".to_owned(),
                ingress_kind: "cloudflared".to_owned(),
                supports_bot_screen: true,
                capabilities: vec![
                    "rootless_podman".to_owned(),
                    "unix_socket_api".to_owned(),
                    "container_discovery".to_owned(),
                    "container_lifecycle".to_owned(),
                ],
                limitations: Vec::new(),
            },
            paths: PlatformPaths {
                config_dir: PathBuf::from("/fake/config/backplane"),
                data_dir: PathBuf::from("/fake/data/backplane"),
                state_dir: PathBuf::from("/fake/state/backplane"),
                runtime_dir: PathBuf::from("/fake/run/backplane"),
                runtime_endpoint: Some(RuntimeEndpoint::UnixSocket(PathBuf::from(
                    "/fake/podman.sock",
                ))),
            },
            facts: HostFacts {
                hostname: "fake-node-01".to_owned(),
                cpu_count: 8,
                memory_total_bytes: 16 * 1024 * 1024 * 1024,
                disk_available_bytes: Some(128 * 1024 * 1024 * 1024),
                hardware: NodeHardware::default(),
            },
            metrics: None,
            runtime,
            service_manager: Arc::new(FakeServiceManager::default()),
            ingress: Arc::new(FakeIngressConnector::default()),
        }
    }

    /// Returns a handle to the underlying [`FakeRuntime`] to mutate containers or inject errors.
    #[must_use]
    pub fn fake_runtime(&self) -> Arc<FakeRuntime> {
        self.runtime.clone()
    }

    /// Overrides the [`HostFacts`] returned by [`HostPlatform::probe`].
    #[must_use]
    pub fn with_facts(mut self, facts: HostFacts) -> Self {
        self.facts = facts;
        self
    }

    /// Overrides the [`PlatformCapabilities`] returned by [`HostPlatform::capabilities`].
    #[must_use]
    pub fn with_capabilities(mut self, capabilities: PlatformCapabilities) -> Self {
        self.capabilities = capabilities;
        self
    }

    /// Overrides the optional [`NodeMetricSample`] returned by [`HostPlatform::sample_metrics`].
    #[must_use]
    pub fn with_metrics(mut self, metrics: Option<NodeMetricSample>) -> Self {
        self.metrics = metrics;
        self
    }
}

impl SystemProbe for FakePlatform {
    fn host_facts(&self) -> Result<HostFacts, PlatformError> {
        Ok(self.facts.clone())
    }
}

impl HostPlatform for FakePlatform {
    fn capabilities(&self) -> PlatformCapabilities {
        self.capabilities.clone()
    }

    fn paths(&self) -> &PlatformPaths {
        &self.paths
    }

    fn probe(&self) -> Result<HostFacts, PlatformError> {
        self.host_facts()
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
        self.metrics.clone()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use backplane_domain::{
        HealthStatus, LABEL_INSTANCE_ID, LABEL_MANAGED, LABEL_MANAGED_TRUE, LABEL_NODE_ID,
    };

    use super::*;

    #[tokio::test]
    async fn fake_platform_serves_configured_containers_and_error_injection() {
        let container = RuntimeContainer {
            id: "cid-1".to_owned(),
            name: "hermes-alpha".to_owned(),
            image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
            state: "running".to_owned(),
            status_text: Some("Up 5m (healthy)".to_owned()),
            health: Some(HealthStatus::Healthy),
            ports: Vec::new(),
            labels: BTreeMap::new(),
            restart_count: None,
            version: None,
            image_digest: None,
            image_created_at: None,
        };

        let platform = FakePlatform::with_containers(vec![container.clone()]);
        let list = platform
            .runtime()
            .list_containers()
            .await
            .expect("list fake containers");
        assert_eq!(list, vec![container]);

        let found = platform
            .runtime()
            .inspect_container("hermes-alpha")
            .await
            .expect("inspect by name");
        assert_eq!(found.id, "cid-1");

        let missing = platform.runtime().inspect_container("nope").await;
        assert!(matches!(missing, Err(PlatformError::NotFound { .. })));

        platform
            .fake_runtime()
            .set_failure(Some("simulated disconnect".to_owned()));
        let failed = platform.runtime().list_containers().await;
        assert!(matches!(failed, Err(PlatformError::Transport { .. })));
    }

    #[tokio::test]
    async fn fake_runtime_enforces_label_guard_and_records_lifecycle_calls() {
        let unmanaged = RuntimeContainer {
            id: "cid-unmanaged".to_owned(),
            name: "hermes-dai".to_owned(),
            image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
            state: "running".to_owned(),
            status_text: Some("Up 10m".to_owned()),
            health: Some(HealthStatus::Healthy),
            ports: Vec::new(),
            labels: BTreeMap::new(),
            restart_count: None,
            version: None,
            image_digest: None,
            image_created_at: None,
        };

        let platform = FakePlatform::with_containers(vec![unmanaged]);
        let rt = platform.fake_runtime();

        // Unmanaged container must be rejected without recording any mutation.
        let err = rt
            .stop_container("hermes-dai", "node-1:hermes-dai")
            .await
            .expect_err("unmanaged stop must fail");
        assert!(matches!(err, PlatformError::UnmanagedContainer { .. }));
        assert!(rt.calls().is_empty());

        let expected_id = "node-1:hermes-managed";
        let spec = CreateContainerSpec {
            name: "hermes-managed".to_owned(),
            image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
            command: vec!["gateway".to_owned(), "run".to_owned()],
            labels: BTreeMap::from([
                (LABEL_MANAGED.to_owned(), LABEL_MANAGED_TRUE.to_owned()),
                (LABEL_INSTANCE_ID.to_owned(), expected_id.to_owned()),
                (LABEL_NODE_ID.to_owned(), "node-1".to_owned()),
            ]),
            env: BTreeMap::new(),
            host_port: 19120,
            data_dir: PathBuf::from("/var/lib/backplane/instances/hermes-managed"),
            memory_bytes: Some(1024 * 1024 * 1024),
            cpus: Some(1.0),
            shm_bytes: None,
            pids_limit: Some(256),
        };

        let cid = rt
            .create_container(&spec)
            .await
            .expect("create managed container");
        assert_eq!(cid, "fake-hermes-managed");

        // Wrong instance ID must be rejected even though container is managed.
        let wrong_id = rt
            .start_container("hermes-managed", "node-1:other-name")
            .await
            .expect_err("mismatched instance id must fail");
        assert!(matches!(wrong_id, PlatformError::UnmanagedContainer { .. }));

        rt.start_container("hermes-managed", expected_id)
            .await
            .expect("start managed");
        assert_eq!(
            rt.inspect_container("hermes-managed")
                .await
                .expect("inspect")
                .state,
            "running"
        );

        rt.stop_container("hermes-managed", expected_id)
            .await
            .expect("stop managed");
        assert_eq!(
            rt.inspect_container("hermes-managed")
                .await
                .expect("inspect")
                .state,
            "exited"
        );

        rt.restart_container("hermes-managed", expected_id)
            .await
            .expect("restart managed");
        assert_eq!(
            rt.inspect_container("hermes-managed")
                .await
                .expect("inspect")
                .state,
            "running"
        );

        rt.rename_container("hermes-managed", expected_id, "hermes-managed-backup")
            .await
            .expect("rename managed");
        assert_eq!(
            rt.inspect_container("hermes-managed-backup")
                .await
                .expect("inspect renamed")
                .id,
            "fake-hermes-managed"
        );
        rt.rename_container("hermes-managed-backup", expected_id, "hermes-managed")
            .await
            .expect("rename managed back");

        let exec_out = rt
            .exec_in_container(
                "hermes-managed",
                expected_id,
                &ExecSpec {
                    cmd: vec!["hermes".to_owned(), "--version".to_owned()],
                    user: Some("hermes".to_owned()),
                    stdin: Some(b"secret\n".to_vec()),
                },
            )
            .await
            .expect("exec on managed container");
        assert_eq!(exec_out.exit_code, 0);
        assert_eq!(rt.exec_calls().len(), 1);
        assert_eq!(rt.exec_stdins(), vec![Some(b"secret\n".to_vec())]);
        assert!(
            !format!("{:?}", rt.exec_calls()).contains("secret"),
            "exec call Debug must never expose stdin secrets"
        );

        let shm_err = rt
            .update_container_resources(
                "hermes-managed",
                expected_id,
                &UpdateContainerResourcesSpec {
                    shm_bytes: Some(512 * 1024 * 1024),
                    ..Default::default()
                },
            )
            .await
            .expect_err("shm live update must fail");
        assert!(matches!(
            shm_err,
            PlatformError::UnsupportedOperation { .. }
        ));

        rt.update_container_resources(
            "hermes-managed",
            expected_id,
            &UpdateContainerResourcesSpec {
                memory_bytes: Some(2 * 1024 * 1024 * 1024),
                cpus: Some(2.0),
                shm_bytes: None,
                pids_limit: Some(512),
            },
        )
        .await
        .expect("live resource update succeeds");

        rt.remove_container("hermes-managed", expected_id, true)
            .await
            .expect("remove managed");
        assert!(matches!(
            rt.inspect_container("hermes-managed").await,
            Err(PlatformError::NotFound { .. })
        ));
        assert_eq!(rt.calls().len(), 8);
    }
}
