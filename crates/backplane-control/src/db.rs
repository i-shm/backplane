//! SQLite persistence layer with embedded migrations, fleet queries, and durable lifecycle jobs.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::str::FromStr;
use std::time::Duration;

use backplane_domain::{
    AgentHeartbeat, AgentJob, AuditEvent, AuditLogResponse, AuditOutcome, CreateInstanceJobPayload,
    CreateInstanceRequest, CreateInstanceResponse, DEFAULT_WEBAPP_USERNAME, DesktopStatus,
    FleetSnapshot, FleetSummary, HERMES_GATEWAY_PORT, HealthStatus, InstanceAction,
    InstanceActionJobPayload, InstanceId, InstanceProfile, InstanceSpec, InstanceState,
    InstanceSummary, JobKind, JobResultRequest, JobResultStatus, JobStatus, JobSummary,
    NodeCredentialStatus, NodeCredentialSummary, NodeGpuMetric, NodeHardware, NodeId,
    NodeMetricSample, NodeStatus, NodeSummary, PlatformCapabilities, PortMapping,
    RemoveInstanceRequest, RemoveMode, ReportedInstance, Role, UpdateInstanceJobPayload,
    UpdateInstanceRequest, UpdateInstanceResourcesRequest, UpdateInstanceResourcesResponse,
    UpdateResourcesJobPayload, WebappCredentials, WebappProvisioning, validate_image_reference,
    validate_webapp_username,
};
use chrono::{DateTime, SecondsFormat, Utc};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteRow};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use crate::error::StoreError;

/// Default node heartbeat freshness threshold in seconds (30s).
pub const DEFAULT_STALE_AFTER_SECS: i64 = 30;

const DESIRED_STATE_RUNNING: &str = "running";
const DESIRED_STATE_STOPPED: &str = "stopped";
const DESIRED_STATE_DELETED: &str = "deleted";

/// Persisted admin session row stored in `admin_sessions` (stores only the SHA-256 hash of the
/// session token, never plaintext).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRecord {
    /// Opaque session identifier.
    pub id: String,
    /// Hex-encoded SHA-256 hash of the raw session cookie token.
    pub token_hash: String,
    /// Authenticated username.
    pub user: String,
    /// Effective RBAC role.
    pub role: Role,
    /// UTC creation timestamp.
    pub created_at: DateTime<Utc>,
    /// UTC absolute expiration timestamp.
    pub expires_at: DateTime<Utc>,
    /// Optional UTC revocation timestamp.
    pub revoked_at: Option<DateTime<Utc>>,
    /// UTC timestamp of most recent authenticated activity.
    pub last_seen_at: DateTime<Utc>,
}

/// Input parameters for inserting a newly minted admin session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSessionInput {
    /// Opaque session identifier.
    pub id: String,
    /// Hex-encoded SHA-256 hash of the raw session cookie token.
    pub token_hash: String,
    /// Authenticated username.
    pub user: String,
    /// Effective RBAC role.
    pub role: Role,
    /// UTC creation timestamp (also used as initial `last_seen_at`).
    pub created_at: DateTime<Utc>,
    /// UTC absolute expiration timestamp.
    pub expires_at: DateTime<Utc>,
}

/// Persisted DB user row stored in `admin_users`.
#[derive(Clone, PartialEq, Eq)]
pub struct AdminUserRecord {
    /// Unique login username.
    pub username: String,
    /// Encoded PBKDF2-HMAC-SHA256 password hash.
    pub password_hash: String,
    /// Assigned RBAC role.
    pub role: Role,
    /// Whether this account is disabled.
    pub disabled: bool,
    /// UTC creation timestamp.
    pub created_at: DateTime<Utc>,
    /// UTC last-updated timestamp.
    pub updated_at: DateTime<Utc>,
}

impl fmt::Debug for AdminUserRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AdminUserRecord")
            .field("username", &self.username)
            .field("password_hash", &"[REDACTED]")
            .field("role", &self.role)
            .field("disabled", &self.disabled)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

/// Persisted per-node agent credential row stored in `agent_node_credentials` (stores only the
/// lowercase hex SHA-256 hash of the issued token, never plaintext).
#[derive(Clone, PartialEq, Eq)]
pub struct NodeCredentialRecord {
    /// Unique credential token identifier.
    pub id: String,
    /// Bound node UUID.
    pub node_id: NodeId,
    /// Lowercase hex SHA-256 hash of the raw credential token.
    pub secret_hash: String,
    /// Credential lifecycle state (`active` or `revoked`).
    pub status: NodeCredentialStatus,
    /// UTC creation timestamp.
    pub created_at: DateTime<Utc>,
    /// Optional UTC rotation timestamp.
    pub rotated_at: Option<DateTime<Utc>>,
    /// Optional UTC revocation timestamp.
    pub revoked_at: Option<DateTime<Utc>>,
    /// Optional UTC timestamp of most recent authenticated agent request.
    pub last_used_at: Option<DateTime<Utc>>,
}

impl NodeCredentialRecord {
    /// Converts this internal record into a public [`NodeCredentialSummary`] omitting `secret_hash`.
    #[must_use]
    pub fn to_summary(&self) -> NodeCredentialSummary {
        NodeCredentialSummary {
            id: self.id.clone(),
            node_id: self.node_id,
            status: self.status,
            created_at: self.created_at,
            rotated_at: self.rotated_at,
            revoked_at: self.revoked_at,
            last_used_at: self.last_used_at,
        }
    }
}

impl fmt::Debug for NodeCredentialRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NodeCredentialRecord")
            .field("id", &self.id)
            .field("node_id", &self.node_id)
            .field("secret_hash", &"[REDACTED]")
            .field("status", &self.status)
            .field("created_at", &self.created_at)
            .field("rotated_at", &self.rotated_at)
            .field("revoked_at", &self.revoked_at)
            .field("last_used_at", &self.last_used_at)
            .finish()
    }
}

/// Input payload for appending a record to `audit_events`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEventInput {
    /// UTC timestamp of the event.
    pub at: DateTime<Utc>,
    /// Username or principal performing the action.
    pub actor: String,
    /// Effective RBAC role when known.
    pub role: Option<Role>,
    /// Structured action name (for example `auth.login`, `instance.create`, `rbac.denied`).
    pub action: String,
    /// Optional target identifier (instance ID, session ID, or request path).
    pub target: Option<String>,
    /// Outcome classification.
    pub outcome: AuditOutcome,
    /// Optional client IP address.
    pub ip: Option<String>,
    /// Optional non-secret structured details payload.
    pub details: Option<serde_json::Value>,
}

/// Query filter for listing persisted audit events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditFilter {
    /// Maximum number of records to return.
    pub limit: u32,
    /// Zero-based pagination offset.
    pub offset: u64,
    /// Optional lower bound (`at >= since`).
    pub since: Option<DateTime<Utc>>,
    /// Optional exact actor filter.
    pub actor: Option<String>,
    /// Optional exact action filter.
    pub action: Option<String>,
    /// Optional exact outcome filter.
    pub outcome: Option<AuditOutcome>,
}

impl Default for AuditFilter {
    fn default() -> Self {
        Self {
            limit: 50,
            offset: 0,
            since: None,
            actor: None,
            action: None,
            outcome: None,
        }
    }
}

/// SQLite-backed store for nodes, instances, declarative revisions, and durable lifecycle jobs.
#[derive(Debug, Clone)]
pub struct Store {
    pool: SqlitePool,
}

impl Store {
    /// Connects to SQLite, enables foreign keys and WAL mode, and runs embedded migrations.
    ///
    /// # Errors
    /// Returns [`StoreError`] if connection or migration fails.
    pub async fn connect(database_url: &str) -> Result<Self, StoreError> {
        let options = SqliteConnectOptions::from_str(database_url)?
            .create_if_missing(true)
            .foreign_keys(true)
            .journal_mode(SqliteJournalMode::Wal)
            .busy_timeout(Duration::from_secs(5));

        let pool = SqlitePoolOptions::new()
            .max_connections(5)
            .connect_with(options)
            .await?;

        let store = Self { pool };
        store.migrate().await?;
        Ok(store)
    }

    /// Wraps an existing [`SqlitePool`].
    #[must_use]
    pub const fn from_pool(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Runs embedded SQLx migrations against the configured database.
    ///
    /// # Errors
    /// Returns [`StoreError::Migrate`] if migration execution fails.
    pub async fn migrate(&self) -> Result<(), StoreError> {
        sqlx::migrate!("./migrations").run(&self.pool).await?;
        Ok(())
    }

    /// Idempotently upserts a node heartbeat and synchronizes its reported instances.
    ///
    /// Instance identifiers are derived deterministically from `(node_id, container_name)`.
    ///
    /// Reconciliation policy for existing rows on this node:
    /// - **Reported containers** update actual runtime fields (`image`, `state`, `health`, `url`,
    ///   `status_text`, `ports_json`, `updated_at`) while preserving `managed`, `desired_state`,
    ///   `spec_json`, `revision`, and `last_job_id`.
    /// - **Absent unmanaged rows** (`managed = 0`) are deleted (preserving Phase 1 discovery semantics).
    /// - **Absent managed rows** (`managed = 1`) are preserved:
    ///   - rows with `desired_state = 'deleted'` remain hidden tombstones;
    ///   - rows in `pending`, `provisioning`, or `failed` stay as-is while creation settles;
    ///   - previously active managed containers unexpectedly missing from a heartbeat are marked
    ///     `degraded` / `health = unknown` so drift is visible without wiping spec metadata.
    ///
    /// # Errors
    /// Returns [`StoreError::NodeNameConflict`] if a different node already owns `heartbeat.node.name`,
    /// or [`StoreError::Sqlx`] on database failures.
    pub async fn upsert_heartbeat(
        &self,
        heartbeat: &AgentHeartbeat,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let node_id_str = heartbeat.node_id.to_string();
        let node_name = heartbeat.node.name.trim();
        let now_str = format_timestamp(now);
        let platform_json = serde_json::to_string(&heartbeat.platform)?;
        let hardware_json = serde_json::to_string(&heartbeat.node.hardware)?;

        let mut tx = self.pool.begin().await?;

        let existing_owner: Option<String> =
            sqlx::query_scalar("SELECT id FROM nodes WHERE name = ?1")
                .bind(node_name)
                .fetch_optional(&mut *tx)
                .await?;

        if let Some(existing_node_id) = existing_owner.filter(|id| id != &node_id_str) {
            return Err(StoreError::NodeNameConflict {
                name: node_name.to_owned(),
                existing_node_id,
            });
        }

        let cpu_count = i64::from(heartbeat.node.cpu_count);
        let memory_total_bytes =
            i64::try_from(heartbeat.node.memory_total_bytes).unwrap_or(i64::MAX);
        let disk_available_bytes = heartbeat
            .node
            .disk_available_bytes
            .map(|v| i64::try_from(v).unwrap_or(i64::MAX));

        sqlx::query(
            r#"
            INSERT INTO nodes (
                id, name, status, last_seen_at, cpu_count, memory_total_bytes,
                disk_available_bytes, podman_version, agent_version, platform_json,
                hardware_json, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
            ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                status = excluded.status,
                last_seen_at = excluded.last_seen_at,
                cpu_count = excluded.cpu_count,
                memory_total_bytes = excluded.memory_total_bytes,
                disk_available_bytes = excluded.disk_available_bytes,
                podman_version = excluded.podman_version,
                agent_version = excluded.agent_version,
                platform_json = excluded.platform_json,
                hardware_json = excluded.hardware_json,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(&node_id_str)
        .bind(node_name)
        .bind(NodeStatus::Online.as_str())
        .bind(&now_str)
        .bind(cpu_count)
        .bind(memory_total_bytes)
        .bind(disk_available_bytes)
        .bind(&heartbeat.node.podman_version)
        .bind(&heartbeat.node.agent_version)
        .bind(&platform_json)
        .bind(&hardware_json)
        .bind(&now_str)
        .execute(&mut *tx)
        .await?;

        if let Some(sample) = &heartbeat.metrics {
            let sampled_at_str = format_timestamp(sample.sampled_at);
            let gpus_json = serde_json::to_string(&sample.gpus)?;
            let prune_cutoff = format_timestamp(now - chrono::Duration::days(7));

            sqlx::query(
                r#"
                INSERT OR REPLACE INTO node_metrics (
                    node_id, sampled_at, cpu_percent, load1,
                    memory_used_bytes, memory_total_bytes,
                    swap_used_bytes, swap_total_bytes,
                    disk_used_bytes, disk_total_bytes,
                    gpus_json
                )
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                "#,
            )
            .bind(&node_id_str)
            .bind(&sampled_at_str)
            .bind(sample.cpu_percent)
            .bind(sample.load1)
            .bind(i64::try_from(sample.memory_used_bytes).unwrap_or(i64::MAX))
            .bind(i64::try_from(sample.memory_total_bytes).unwrap_or(i64::MAX))
            .bind(i64::try_from(sample.swap_used_bytes).unwrap_or(i64::MAX))
            .bind(i64::try_from(sample.swap_total_bytes).unwrap_or(i64::MAX))
            .bind(i64::try_from(sample.disk_used_bytes).unwrap_or(i64::MAX))
            .bind(i64::try_from(sample.disk_total_bytes).unwrap_or(i64::MAX))
            .bind(&gpus_json)
            .execute(&mut *tx)
            .await?;

            sqlx::query(
                r#"
                DELETE FROM node_metrics
                WHERE node_id = ?1 AND sampled_at < ?2
                "#,
            )
            .bind(&node_id_str)
            .bind(&prune_cutoff)
            .execute(&mut *tx)
            .await?;
        }

        // Deduplicate instances within a single heartbeat by normalized name.
        let mut deduped: BTreeMap<String, &ReportedInstance> = BTreeMap::new();
        for inst in &heartbeat.instances {
            let clean_name = inst.name.trim().trim_start_matches('/').to_owned();
            if !clean_name.is_empty() {
                deduped.insert(clean_name, inst);
            }
        }

        let mut reported_ids: HashSet<String> = HashSet::with_capacity(deduped.len());
        for (clean_name, inst) in deduped {
            let instance_id = InstanceId::deterministic(heartbeat.node_id, &clean_name);
            let ports_json = serde_json::to_string(&inst.ports)?;
            let reported_profile = inst.profile.map(InstanceProfile::as_str);
            let desktop_status_json = match &inst.desktop_status {
                Some(status) => Some(serde_json::to_string(status)?),
                None => None,
            };
            reported_ids.insert(instance_id.0.clone());

            sqlx::query(
                r#"
                INSERT INTO instances (
                    id, node_id, name, image, state, health, url, status_text, ports_json,
                    profile, version, image_digest, image_created_at, desktop_status_json,
                    updated_at
                )
                VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9,
                    COALESCE(?10, 'headless'), ?11, ?12, ?13, ?14,
                    ?15
                )
                ON CONFLICT(node_id, name) DO UPDATE SET
                    id = excluded.id,
                    image = excluded.image,
                    state = excluded.state,
                    health = excluded.health,
                    url = excluded.url,
                    status_text = excluded.status_text,
                    ports_json = excluded.ports_json,
                    profile = COALESCE(?10, instances.profile),
                    version = CASE
                        WHEN excluded.version IS NOT NULL THEN excluded.version
                        WHEN excluded.image = instances.image
                             AND (
                                 excluded.image_digest IS NULL
                                 OR instances.image_digest IS NULL
                                 OR excluded.image_digest = instances.image_digest
                             )
                        THEN instances.version
                        ELSE NULL
                    END,
                    image_digest = excluded.image_digest,
                    image_created_at = excluded.image_created_at,
                    desktop_status_json = excluded.desktop_status_json,
                    updated_at = excluded.updated_at
                "#,
            )
            .bind(&instance_id.0)
            .bind(&node_id_str)
            .bind(&clean_name)
            .bind(&inst.image)
            .bind(inst.state.as_str())
            .bind(inst.health.as_str())
            .bind(&inst.url)
            .bind(&inst.status_text)
            .bind(&ports_json)
            .bind(reported_profile)
            .bind(&inst.version)
            .bind(&inst.image_digest)
            .bind(&inst.image_created_at)
            .bind(&desktop_status_json)
            .bind(&now_str)
            .execute(&mut *tx)
            .await?;
        }

        let existing_rows = sqlx::query(
            r#"
            SELECT id, managed, state, desired_state
            FROM instances
            WHERE node_id = ?1
            "#,
        )
        .bind(&node_id_str)
        .fetch_all(&mut *tx)
        .await?;

        for row in existing_rows {
            let existing_id: String = row.try_get("id")?;
            if reported_ids.contains(&existing_id) {
                continue;
            }

            let managed_i64: i64 = row.try_get("managed")?;
            if managed_i64 == 0 {
                sqlx::query("DELETE FROM instances WHERE id = ?1")
                    .bind(&existing_id)
                    .execute(&mut *tx)
                    .await?;
                continue;
            }

            let desired_state: Option<String> = row.try_get("desired_state")?;
            if desired_state.as_deref() == Some(DESIRED_STATE_DELETED) {
                continue;
            }

            let state: String = row.try_get("state")?;
            if matches!(state.as_str(), "pending" | "provisioning" | "failed") {
                continue;
            }

            sqlx::query(
                r#"
                UPDATE instances
                SET state = ?1,
                    health = ?2,
                    status_text = ?3,
                    updated_at = ?4
                WHERE id = ?5
                "#,
            )
            .bind(InstanceState::Degraded.as_str())
            .bind(HealthStatus::Unknown.as_str())
            .bind("managed container absent from heartbeat")
            .bind(&now_str)
            .bind(&existing_id)
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;
        Ok(())
    }

    /// Validates a managed instance specification, records revision 1, and enqueues a
    /// `create_instance` job atomically.
    ///
    /// Replaying the same `(node_id, idempotency_key)` for a `create_instance` job returns
    /// the existing `(instance, job)` pair without creating duplicate rows.
    ///
    /// # Errors
    /// Returns [`StoreError`] on spec validation failure, missing node, duplicate instance name,
    /// idempotency conflict, or database failure.
    pub async fn enqueue_create_instance(
        &self,
        input: CreateInstanceRequest,
        idempotency_key: &str,
        now: DateTime<Utc>,
    ) -> Result<CreateInstanceResponse, StoreError> {
        let key = idempotency_key.trim();
        if key.is_empty() {
            return Err(StoreError::InvalidSpec(
                backplane_domain::DomainError::InvalidInstanceSpec {
                    field: "idempotency_key",
                    reason: "idempotency key must not be empty".to_owned(),
                },
            ));
        }

        let provision_webapp = input.provision_webapp;
        let requested_webapp_username = input.webapp_username.clone();
        let spec = InstanceSpec::from_input(input)?;
        let webapp_username = match requested_webapp_username.as_deref() {
            Some(raw) => validate_webapp_username(raw)?,
            None => DEFAULT_WEBAPP_USERNAME.to_owned(),
        };
        let node_id_str = spec.node_id.to_string();
        let instance_id = spec.instance_id();
        let now_str = format_timestamp(now);

        let mut tx = self.pool.begin().await?;

        // Idempotent replay check before conflict checks.
        if let Some(existing_job_row) = sqlx::query(
            r#"
            SELECT
                id, kind, node_id, instance_id, status, idempotency_key,
                attempts, error, result_json, created_at, started_at, finished_at
            FROM jobs
            WHERE node_id = ?1 AND idempotency_key = ?2
            "#,
        )
        .bind(&node_id_str)
        .bind(key)
        .fetch_optional(&mut *tx)
        .await?
        {
            let existing_job = decode_job_summary(&existing_job_row)?;
            if existing_job.kind != JobKind::CreateInstance {
                return Err(StoreError::IdempotencyKeyConflict {
                    key: key.to_owned(),
                });
            }

            let target_instance_id = existing_job
                .instance_id
                .as_ref()
                .map(InstanceId::as_str)
                .unwrap_or(instance_id.as_str());

            let inst_row = sqlx::query(
                r#"
                SELECT
                    id, node_id, name, image, state, health, url, status_text, ports_json,
                    managed, desired_state, spec_json, revision, last_job_id,
                    profile, version, image_digest, image_created_at, desktop_status_json,
                    updated_at
                FROM instances
                WHERE id = ?1
                "#,
            )
            .bind(target_instance_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| StoreError::InstanceNotFound {
                instance_id: target_instance_id.to_owned(),
            })?;

            let instance = decode_instance_summary(&inst_row, false)?;
            tx.commit().await?;
            return Ok(CreateInstanceResponse {
                instance,
                job: existing_job,
                webapp: None,
            });
        }

        // Verify target node exists.
        let node_exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM nodes WHERE id = ?1")
            .bind(&node_id_str)
            .fetch_optional(&mut *tx)
            .await?;
        if node_exists.is_none() {
            return Err(StoreError::NodeNotFound {
                node_id: spec.node_id,
            });
        }

        // Reject duplicate names across both discovered unmanaged containers and active managed instances.
        if let Some(existing_inst) = sqlx::query(
            r#"
            SELECT id, managed, desired_state
            FROM instances
            WHERE node_id = ?1 AND name = ?2
            "#,
        )
        .bind(&node_id_str)
        .bind(&spec.name)
        .fetch_optional(&mut *tx)
        .await?
        {
            let existing_id: String = existing_inst.try_get("id")?;
            let managed_i64: i64 = existing_inst.try_get("managed")?;
            let desired_state: Option<String> = existing_inst.try_get("desired_state")?;

            if managed_i64 != 0 && desired_state.as_deref() == Some(DESIRED_STATE_DELETED) {
                // Allow re-creating a previously deleted managed instance name cleanly.
                sqlx::query("DELETE FROM instances WHERE id = ?1")
                    .bind(&existing_id)
                    .execute(&mut *tx)
                    .await?;
            } else {
                return Err(StoreError::InstanceAlreadyExists {
                    node_id: spec.node_id,
                    name: spec.name,
                });
            }
        }

        let job_id = Uuid::new_v4().to_string();
        let revision: u32 = 1;
        let spec_json = serde_json::to_string(&spec)?;
        let planned_ports = vec![PortMapping {
            container_port: HERMES_GATEWAY_PORT,
            host_port: Some(spec.host_port),
            host_ip: Some("127.0.0.1".to_owned()),
            protocol: "tcp".to_owned(),
        }];
        let ports_json = serde_json::to_string(&planned_ports)?;
        let (webapp_provisioning, webapp_credentials) = if provision_webapp {
            let password = generate_webapp_password();
            (
                Some(WebappProvisioning {
                    username: webapp_username.clone(),
                    password: password.clone(),
                    public_url: spec.public_url.clone(),
                }),
                Some(WebappCredentials {
                    username: webapp_username,
                    password,
                    url: spec.public_url.clone(),
                }),
            )
        } else {
            (None, None)
        };
        let payload = CreateInstanceJobPayload {
            instance_id: instance_id.clone(),
            revision,
            spec: spec.clone(),
            webapp: webapp_provisioning,
        };
        let payload_json = serde_json::to_string(&payload)?;

        sqlx::query(
            r#"
            INSERT INTO instances (
                id, node_id, name, image, state, health, url, status_text, ports_json,
                managed, desired_state, spec_json, revision, last_job_id,
                profile, version, image_digest, image_created_at, desktop_status_json,
                updated_at
            )
            VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9,
                1, ?10, ?11, ?12, ?13,
                ?14, NULL, NULL, NULL, NULL,
                ?15
            )
            "#,
        )
        .bind(&instance_id.0)
        .bind(&node_id_str)
        .bind(&spec.name)
        .bind(&spec.image)
        .bind(InstanceState::Pending.as_str())
        .bind(HealthStatus::Unknown.as_str())
        .bind(&spec.public_url)
        .bind("queued for creation")
        .bind(&ports_json)
        .bind(DESIRED_STATE_RUNNING)
        .bind(&spec_json)
        .bind(i64::from(revision))
        .bind(&job_id)
        .bind(spec.profile.as_str())
        .bind(&now_str)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            r#"
            INSERT INTO instance_revisions (instance_id, revision, spec_json, created_at)
            VALUES (?1, ?2, ?3, ?4)
            "#,
        )
        .bind(&instance_id.0)
        .bind(i64::from(revision))
        .bind(&spec_json)
        .bind(&now_str)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            r#"
            INSERT INTO jobs (
                id, kind, node_id, instance_id, status, idempotency_key,
                payload_json, attempts, error, result_json, created_at, started_at, finished_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, NULL, NULL, ?8, NULL, NULL)
            "#,
        )
        .bind(&job_id)
        .bind(JobKind::CreateInstance.as_str())
        .bind(&node_id_str)
        .bind(&instance_id.0)
        .bind(JobStatus::Pending.as_str())
        .bind(key)
        .bind(&payload_json)
        .bind(&now_str)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        let instance = InstanceSummary {
            id: instance_id.clone(),
            node_id: spec.node_id,
            name: spec.name,
            image: spec.image,
            state: InstanceState::Pending,
            status_text: Some("queued for creation".to_owned()),
            health: HealthStatus::Unknown,
            url: spec.public_url,
            ports: planned_ports,
            managed: true,
            profile: spec.profile,
            version: None,
            version_drift: None,
            image_digest: None,
            image_created_at: None,
            desktop_status: None,
            desired_state: Some(DESIRED_STATE_RUNNING.to_owned()),
            revision,
            last_job_id: Some(job_id.clone()),
            updated_at: now,
        };

        let job = JobSummary {
            id: job_id,
            kind: JobKind::CreateInstance,
            node_id: spec.node_id,
            instance_id: Some(instance_id),
            status: JobStatus::Pending,
            idempotency_key: key.to_owned(),
            attempts: 0,
            error: None,
            result: None,
            created_at: now,
            started_at: None,
            finished_at: None,
        };

        Ok(CreateInstanceResponse {
            instance,
            job,
            webapp: webapp_credentials,
        })
    }

    /// Enqueues a lifecycle action (`start`, `stop`, `restart`, `delete`) for a Backplane-managed
    /// instance.
    ///
    /// Rejects unmanaged discovered containers and missing/deleted instances. Replaying an
    /// identical `(node_id, idempotency_key)` for the same instance and action returns the
    /// existing job; otherwise a concurrent pending/running job for the instance is rejected.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the instance is missing, unmanaged, busy with another active job,
    /// or has an idempotency key conflict.
    pub async fn enqueue_instance_action(
        &self,
        instance_id: &str,
        action: InstanceAction,
        idempotency_key: &str,
        now: DateTime<Utc>,
    ) -> Result<JobSummary, StoreError> {
        self.enqueue_managed_instance_job(
            instance_id,
            action.into_job_kind(),
            false,
            idempotency_key,
            now,
        )
        .await
    }

    /// Enqueues a `delete`, `archive`, or `export` job for a Backplane-managed instance.
    ///
    /// Rejects unmanaged discovered containers and missing/deleted instances. In `export` mode,
    /// `delete_data` is always normalized to `false` because export never removes containers or
    /// host data. Replaying an identical `(node_id, idempotency_key)` for the same target, job
    /// kind, and `delete_data` flag returns the existing job.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the instance is missing, unmanaged, busy with another active job,
    /// or has an idempotency key conflict.
    pub async fn enqueue_instance_remove(
        &self,
        instance_id: &str,
        request: RemoveInstanceRequest,
        idempotency_key: &str,
        now: DateTime<Utc>,
    ) -> Result<JobSummary, StoreError> {
        let delete_data = match request.mode {
            RemoveMode::Export => false,
            RemoveMode::Delete | RemoveMode::Archive => request.delete_data,
        };
        self.enqueue_managed_instance_job(
            instance_id,
            request.mode.into_job_kind(),
            delete_data,
            idempotency_key,
            now,
        )
        .await
    }

    /// Enqueues an `update_instance` job targeting a new image for a Backplane-managed instance.
    ///
    /// The stored spec, revision, and image remain unchanged until the agent reports the update
    /// job succeeded. On failure, the previous spec and revision stay intact.
    ///
    /// # Errors
    /// Returns [`StoreError`] if image validation fails, the instance is missing/unmanaged/busy,
    /// or the idempotency key conflicts with another job.
    pub async fn enqueue_instance_update(
        &self,
        instance_id: &str,
        request: UpdateInstanceRequest,
        idempotency_key: &str,
        now: DateTime<Utc>,
    ) -> Result<JobSummary, StoreError> {
        let key = idempotency_key.trim();
        if key.is_empty() {
            return Err(StoreError::InvalidSpec(
                backplane_domain::DomainError::InvalidInstanceSpec {
                    field: "idempotency_key",
                    reason: "idempotency key must not be empty".to_owned(),
                },
            ));
        }

        let target_image = validate_image_reference(&request.image)?;
        let now_str = format_timestamp(now);
        let mut tx = self.pool.begin().await?;

        let inst_row = sqlx::query(
            r#"
            SELECT id, node_id, name, managed, desired_state, spec_json, revision
            FROM instances
            WHERE id = ?1
            "#,
        )
        .bind(instance_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| StoreError::InstanceNotFound {
            instance_id: instance_id.to_owned(),
        })?;

        let managed_i64: i64 = inst_row.try_get("managed")?;
        let desired_state: Option<String> = inst_row.try_get("desired_state")?;
        if managed_i64 != 0 && desired_state.as_deref() == Some(DESIRED_STATE_DELETED) {
            return Err(StoreError::InstanceNotFound {
                instance_id: instance_id.to_owned(),
            });
        }
        if managed_i64 == 0 {
            return Err(StoreError::InstanceUnmanaged {
                instance_id: instance_id.to_owned(),
            });
        }

        let node_id_raw: String = inst_row.try_get("node_id")?;
        let node_id = parse_uuid(&node_id_raw, "instances.node_id")?;
        let spec_raw: Option<String> = inst_row.try_get("spec_json")?;
        let spec_str = spec_raw
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| StoreError::CorruptedRecord {
                message: format!("managed instance '{instance_id}' is missing spec_json"),
            })?;
        let old_spec: InstanceSpec = serde_json::from_str(spec_str)?;
        let mut new_spec = old_spec.clone();
        new_spec.image = target_image;
        new_spec.validate()?;

        let current_revision_i64: i64 = inst_row.try_get("revision")?;
        let current_revision = u32::try_from(current_revision_i64).unwrap_or(0);
        let target_revision = current_revision.saturating_add(1);

        // Idempotent replay check before active-job conflict check.
        if let Some(existing_row) = sqlx::query(
            r#"
            SELECT
                id, kind, node_id, instance_id, status, idempotency_key,
                payload_json, attempts, error, result_json, created_at, started_at, finished_at
            FROM jobs
            WHERE node_id = ?1 AND idempotency_key = ?2
            "#,
        )
        .bind(&node_id_raw)
        .bind(key)
        .fetch_optional(&mut *tx)
        .await?
        {
            let existing_job = decode_job_summary(&existing_row)?;
            let existing_payload_raw: String = existing_row.try_get("payload_json")?;
            let same_target_image =
                serde_json::from_str::<UpdateInstanceJobPayload>(&existing_payload_raw)
                    .map(|p| p.new_spec.image == new_spec.image)
                    .unwrap_or(false);
            let same_target = existing_job.kind == JobKind::UpdateInstance
                && existing_job.instance_id.as_ref().map(InstanceId::as_str) == Some(instance_id)
                && same_target_image;
            if same_target {
                tx.commit().await?;
                return Ok(existing_job);
            }
            return Err(StoreError::IdempotencyKeyConflict {
                key: key.to_owned(),
            });
        }

        let active_job_id: Option<String> = sqlx::query_scalar(
            r#"
            SELECT id
            FROM jobs
            WHERE instance_id = ?1 AND status IN ('pending', 'running')
            ORDER BY created_at ASC, id ASC
            LIMIT 1
            "#,
        )
        .bind(instance_id)
        .fetch_optional(&mut *tx)
        .await?;

        if let Some(active_id) = active_job_id {
            return Err(StoreError::JobAlreadyInProgress {
                instance_id: instance_id.to_owned(),
                active_job_id: active_id,
            });
        }

        let job_id = Uuid::new_v4().to_string();
        let payload = UpdateInstanceJobPayload {
            instance_id: InstanceId::new(instance_id),
            old_spec,
            new_spec,
            target_revision,
        };
        let payload_json = serde_json::to_string(&payload)?;

        sqlx::query(
            r#"
            INSERT INTO jobs (
                id, kind, node_id, instance_id, status, idempotency_key,
                payload_json, attempts, error, result_json, created_at, started_at, finished_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, NULL, NULL, ?8, NULL, NULL)
            "#,
        )
        .bind(&job_id)
        .bind(JobKind::UpdateInstance.as_str())
        .bind(&node_id_raw)
        .bind(instance_id)
        .bind(JobStatus::Pending.as_str())
        .bind(key)
        .bind(&payload_json)
        .bind(&now_str)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            r#"
            UPDATE instances
            SET last_job_id = ?1,
                updated_at = ?2
            WHERE id = ?3
            "#,
        )
        .bind(&job_id)
        .bind(&now_str)
        .bind(instance_id)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        Ok(JobSummary {
            id: job_id,
            kind: JobKind::UpdateInstance,
            node_id,
            instance_id: Some(InstanceId::new(instance_id)),
            status: JobStatus::Pending,
            idempotency_key: key.to_owned(),
            attempts: 0,
            error: None,
            result: None,
            created_at: now,
            started_at: None,
            finished_at: None,
        })
    }

    /// Validates and persists updated resource limits on a Backplane-managed instance spec,
    /// recording a new revision.
    ///
    /// Rejects unmanaged instances, missing/deleted instances, invalid resource values, and
    /// instances with an active `pending` or `running` job. Updated container limits (`memory_bytes`,
    /// `cpus`, `shm_bytes`, `pids_limit`) take effect on the next container recreate (such as an
    /// instance update); `disk_bytes` is persisted as advisory metadata only.
    ///
    /// # Errors
    /// Returns [`StoreError`] on validation failure, missing/unmanaged/busy instance, or database
    /// errors.
    pub async fn update_instance_resources(
        &self,
        instance_id: &str,
        request: UpdateInstanceResourcesRequest,
        now: DateTime<Utc>,
        stale_after: chrono::Duration,
    ) -> Result<UpdateInstanceResourcesResponse, StoreError> {
        let now_str = format_timestamp(now);
        let mut tx = self.pool.begin().await?;

        let inst_row = sqlx::query(
            r#"
            SELECT id, node_id, managed, desired_state, spec_json, revision
            FROM instances
            WHERE id = ?1
            "#,
        )
        .bind(instance_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| StoreError::InstanceNotFound {
            instance_id: instance_id.to_owned(),
        })?;

        let managed_i64: i64 = inst_row.try_get("managed")?;
        let desired_state: Option<String> = inst_row.try_get("desired_state")?;
        if managed_i64 != 0 && desired_state.as_deref() == Some(DESIRED_STATE_DELETED) {
            return Err(StoreError::InstanceNotFound {
                instance_id: instance_id.to_owned(),
            });
        }
        if managed_i64 == 0 {
            return Err(StoreError::InstanceUnmanaged {
                instance_id: instance_id.to_owned(),
            });
        }

        let active_job_id: Option<String> = sqlx::query_scalar(
            r#"
            SELECT id
            FROM jobs
            WHERE instance_id = ?1 AND status IN ('pending', 'running')
            ORDER BY created_at ASC, id ASC
            LIMIT 1
            "#,
        )
        .bind(instance_id)
        .fetch_optional(&mut *tx)
        .await?;

        if let Some(active_id) = active_job_id {
            return Err(StoreError::JobAlreadyInProgress {
                instance_id: instance_id.to_owned(),
                active_job_id: active_id,
            });
        }

        let spec_raw: Option<String> = inst_row.try_get("spec_json")?;
        let spec_str = spec_raw
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| StoreError::CorruptedRecord {
                message: format!("managed instance '{instance_id}' is missing spec_json"),
            })?;
        let current_spec: InstanceSpec = serde_json::from_str(spec_str)?;
        let updated_spec = current_spec.with_resources(&request)?;
        let updated_spec_json = serde_json::to_string(&updated_spec)?;

        let current_revision_i64: i64 = inst_row.try_get("revision")?;
        let next_revision = u32::try_from(current_revision_i64)
            .unwrap_or(0)
            .saturating_add(1);

        sqlx::query(
            r#"
            UPDATE instances
            SET spec_json = ?1,
                revision = ?2,
                updated_at = ?3
            WHERE id = ?4
            "#,
        )
        .bind(&updated_spec_json)
        .bind(i64::from(next_revision))
        .bind(&now_str)
        .bind(instance_id)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            r#"
            INSERT OR REPLACE INTO instance_revisions (instance_id, revision, spec_json, created_at)
            VALUES (?1, ?2, ?3, ?4)
            "#,
        )
        .bind(instance_id)
        .bind(i64::from(next_revision))
        .bind(&updated_spec_json)
        .bind(&now_str)
        .execute(&mut *tx)
        .await?;

        let node_id_raw: String = inst_row.try_get("node_id")?;
        let node_row = sqlx::query("SELECT status, last_seen_at FROM nodes WHERE id = ?1")
            .bind(&node_id_raw)
            .fetch_optional(&mut *tx)
            .await?;
        let node_offline = match node_row {
            Some(row) => {
                let status_raw: String = row.try_get("status")?;
                let last_seen_raw: String = row.try_get("last_seen_at")?;
                let last_seen_at = parse_timestamp(&last_seen_raw)?;
                status_raw == NodeStatus::Offline.as_str()
                    || now.signed_duration_since(last_seen_at) >= stale_after
            }
            None => false,
        };

        let updated_row = sqlx::query(
            r#"
            SELECT
                id, node_id, name, image, state, health, url, status_text, ports_json,
                managed, desired_state, spec_json, revision, last_job_id,
                profile, version, image_digest, image_created_at, desktop_status_json,
                updated_at
            FROM instances
            WHERE id = ?1
            "#,
        )
        .bind(instance_id)
        .fetch_one(&mut *tx)
        .await?;

        let instance = decode_instance_summary(&updated_row, node_offline)?;
        tx.commit().await?;

        Ok(UpdateInstanceResourcesResponse {
            instance,
            resources: updated_spec.resources(),
            applies_on_next_recreate: true,
        })
    }

    /// Validates a live resource update request and enqueues a durable `update_resources` job.
    ///
    /// Unlike [`Self::update_instance_resources`], the stored instance spec and revision are NOT
    /// updated until the node agent reports the `update_resources` job succeeded. Changing
    /// `shm_bytes` live is forwarded in the payload when it differs from the current spec so the
    /// agent/runtime can explicitly reject it as requiring container recreate.
    ///
    /// # Errors
    /// Returns [`StoreError`] on validation failure, missing/unmanaged/busy instance, idempotency
    /// conflict, or database errors.
    pub async fn enqueue_apply_instance_resources(
        &self,
        instance_id: &str,
        request: UpdateInstanceResourcesRequest,
        idempotency_key: &str,
        now: DateTime<Utc>,
    ) -> Result<JobSummary, StoreError> {
        let key = idempotency_key.trim();
        if key.is_empty() {
            return Err(StoreError::InvalidSpec(
                backplane_domain::DomainError::InvalidInstanceSpec {
                    field: "idempotency_key",
                    reason: "idempotency key must not be empty".to_owned(),
                },
            ));
        }

        let now_str = format_timestamp(now);
        let mut tx = self.pool.begin().await?;

        let inst_row = sqlx::query(
            r#"
            SELECT id, node_id, name, managed, desired_state, spec_json, revision
            FROM instances
            WHERE id = ?1
            "#,
        )
        .bind(instance_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| StoreError::InstanceNotFound {
            instance_id: instance_id.to_owned(),
        })?;

        let managed_i64: i64 = inst_row.try_get("managed")?;
        let desired_state: Option<String> = inst_row.try_get("desired_state")?;
        if managed_i64 != 0 && desired_state.as_deref() == Some(DESIRED_STATE_DELETED) {
            return Err(StoreError::InstanceNotFound {
                instance_id: instance_id.to_owned(),
            });
        }
        if managed_i64 == 0 {
            return Err(StoreError::InstanceUnmanaged {
                instance_id: instance_id.to_owned(),
            });
        }

        let node_id_raw: String = inst_row.try_get("node_id")?;
        let node_id = parse_uuid(&node_id_raw, "instances.node_id")?;
        let name: String = inst_row.try_get("name")?;
        let spec_raw: Option<String> = inst_row.try_get("spec_json")?;
        let spec_str = spec_raw
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| StoreError::CorruptedRecord {
                message: format!("managed instance '{instance_id}' is missing spec_json"),
            })?;
        let current_spec: InstanceSpec = serde_json::from_str(spec_str)?;
        // Validate the patch against the current spec without mutating DB yet.
        let _ = current_spec.with_resources(&request)?;

        let current_revision_i64: i64 = inst_row.try_get("revision")?;
        let target_revision = u32::try_from(current_revision_i64)
            .unwrap_or(0)
            .saturating_add(1);

        let shm_bytes_change = request
            .shm_bytes
            .filter(|&requested| Some(requested) != current_spec.shm_bytes);

        let payload = UpdateResourcesJobPayload {
            instance_id: InstanceId::new(instance_id),
            name,
            host_port: Some(current_spec.host_port),
            memory_bytes: request.memory_bytes,
            cpus: request.cpus,
            shm_bytes: shm_bytes_change,
            pids_limit: request.pids_limit,
            disk_bytes: request.disk_bytes,
            target_revision,
        };

        // Check idempotency replay before active-job conflict check.
        if let Some(existing_row) = sqlx::query(
            r#"
            SELECT
                id, kind, node_id, instance_id, status, idempotency_key,
                payload_json, attempts, error, result_json, created_at, started_at, finished_at
            FROM jobs
            WHERE node_id = ?1 AND idempotency_key = ?2
            "#,
        )
        .bind(&node_id_raw)
        .bind(key)
        .fetch_optional(&mut *tx)
        .await?
        {
            let existing_job = decode_job_summary(&existing_row)?;
            let existing_payload_raw: String = existing_row.try_get("payload_json")?;
            let same_limits =
                serde_json::from_str::<UpdateResourcesJobPayload>(&existing_payload_raw)
                    .map(|p| {
                        p.memory_bytes == payload.memory_bytes
                            && p.cpus == payload.cpus
                            && p.shm_bytes == payload.shm_bytes
                            && p.pids_limit == payload.pids_limit
                            && p.disk_bytes == payload.disk_bytes
                    })
                    .unwrap_or(false);
            let same_target = existing_job.kind == JobKind::UpdateResources
                && existing_job.instance_id.as_ref().map(InstanceId::as_str) == Some(instance_id)
                && same_limits;
            if same_target {
                tx.commit().await?;
                return Ok(existing_job);
            }
            return Err(StoreError::IdempotencyKeyConflict {
                key: key.to_owned(),
            });
        }

        let active_job_id: Option<String> = sqlx::query_scalar(
            r#"
            SELECT id
            FROM jobs
            WHERE instance_id = ?1 AND status IN ('pending', 'running')
            ORDER BY created_at ASC, id ASC
            LIMIT 1
            "#,
        )
        .bind(instance_id)
        .fetch_optional(&mut *tx)
        .await?;

        if let Some(active_id) = active_job_id {
            return Err(StoreError::JobAlreadyInProgress {
                instance_id: instance_id.to_owned(),
                active_job_id: active_id,
            });
        }

        let job_id = Uuid::new_v4().to_string();
        let payload_json = serde_json::to_string(&payload)?;

        sqlx::query(
            r#"
            INSERT INTO jobs (
                id, kind, node_id, instance_id, status, idempotency_key,
                payload_json, attempts, error, result_json, created_at, started_at, finished_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, NULL, NULL, ?8, NULL, NULL)
            "#,
        )
        .bind(&job_id)
        .bind(JobKind::UpdateResources.as_str())
        .bind(&node_id_raw)
        .bind(instance_id)
        .bind(JobStatus::Pending.as_str())
        .bind(key)
        .bind(&payload_json)
        .bind(&now_str)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            r#"
            UPDATE instances
            SET last_job_id = ?1,
                updated_at = ?2
            WHERE id = ?3
            "#,
        )
        .bind(&job_id)
        .bind(&now_str)
        .bind(instance_id)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        Ok(JobSummary {
            id: job_id,
            kind: JobKind::UpdateResources,
            node_id,
            instance_id: Some(InstanceId::new(instance_id)),
            status: JobStatus::Pending,
            idempotency_key: key.to_owned(),
            attempts: 0,
            error: None,
            result: None,
            created_at: now,
            started_at: None,
            finished_at: None,
        })
    }

    async fn enqueue_managed_instance_job(
        &self,
        instance_id: &str,
        job_kind: JobKind,
        delete_data: bool,
        idempotency_key: &str,
        now: DateTime<Utc>,
    ) -> Result<JobSummary, StoreError> {
        let key = idempotency_key.trim();
        if key.is_empty() {
            return Err(StoreError::InvalidSpec(
                backplane_domain::DomainError::InvalidInstanceSpec {
                    field: "idempotency_key",
                    reason: "idempotency key must not be empty".to_owned(),
                },
            ));
        }

        let now_str = format_timestamp(now);

        let mut tx = self.pool.begin().await?;

        let inst_row = sqlx::query(
            r#"
            SELECT id, node_id, name, managed, desired_state, spec_json, ports_json
            FROM instances
            WHERE id = ?1
            "#,
        )
        .bind(instance_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| StoreError::InstanceNotFound {
            instance_id: instance_id.to_owned(),
        })?;

        let managed_i64: i64 = inst_row.try_get("managed")?;
        let desired_state: Option<String> = inst_row.try_get("desired_state")?;
        if managed_i64 != 0 && desired_state.as_deref() == Some(DESIRED_STATE_DELETED) {
            return Err(StoreError::InstanceNotFound {
                instance_id: instance_id.to_owned(),
            });
        }
        if managed_i64 == 0 {
            return Err(StoreError::InstanceUnmanaged {
                instance_id: instance_id.to_owned(),
            });
        }

        let node_id_raw: String = inst_row.try_get("node_id")?;
        let node_id = parse_uuid(&node_id_raw, "instance.node_id")?;
        let name: String = inst_row.try_get("name")?;
        let spec_raw: Option<String> = inst_row.try_get("spec_json")?;
        let ports_raw: String = inst_row.try_get("ports_json")?;
        let (host_port, data_dir) = resolve_instance_spec_hints(spec_raw.as_deref(), &ports_raw)?;

        // Check idempotency key first so replays return the original job even if it is still active.
        if let Some(existing_row) = sqlx::query(
            r#"
            SELECT
                id, kind, node_id, instance_id, status, idempotency_key,
                payload_json, attempts, error, result_json, created_at, started_at, finished_at
            FROM jobs
            WHERE node_id = ?1 AND idempotency_key = ?2
            "#,
        )
        .bind(&node_id_raw)
        .bind(key)
        .fetch_optional(&mut *tx)
        .await?
        {
            let existing_job = decode_job_summary(&existing_row)?;
            let existing_payload_raw: String = existing_row.try_get("payload_json")?;
            let same_delete_data =
                serde_json::from_str::<InstanceActionJobPayload>(&existing_payload_raw)
                    .map(|p| p.delete_data == delete_data)
                    .unwrap_or(false);
            let same_target = existing_job.kind == job_kind
                && existing_job.instance_id.as_ref().map(InstanceId::as_str) == Some(instance_id)
                && same_delete_data;
            if same_target {
                tx.commit().await?;
                return Ok(existing_job);
            }
            return Err(StoreError::IdempotencyKeyConflict {
                key: key.to_owned(),
            });
        }

        // Enforce at most one pending/running job per instance at a time.
        let active_job_id: Option<String> = sqlx::query_scalar(
            r#"
            SELECT id
            FROM jobs
            WHERE instance_id = ?1 AND status IN ('pending', 'running')
            ORDER BY created_at ASC, id ASC
            LIMIT 1
            "#,
        )
        .bind(instance_id)
        .fetch_optional(&mut *tx)
        .await?;

        if let Some(active_id) = active_job_id {
            return Err(StoreError::JobAlreadyInProgress {
                instance_id: instance_id.to_owned(),
                active_job_id: active_id,
            });
        }

        let job_id = Uuid::new_v4().to_string();
        let payload = InstanceActionJobPayload {
            instance_id: InstanceId::new(instance_id),
            name,
            host_port,
            data_dir,
            delete_data,
        };
        let payload_json = serde_json::to_string(&payload)?;

        sqlx::query(
            r#"
            INSERT INTO jobs (
                id, kind, node_id, instance_id, status, idempotency_key,
                payload_json, attempts, error, result_json, created_at, started_at, finished_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, NULL, NULL, ?8, NULL, NULL)
            "#,
        )
        .bind(&job_id)
        .bind(job_kind.as_str())
        .bind(&node_id_raw)
        .bind(instance_id)
        .bind(JobStatus::Pending.as_str())
        .bind(key)
        .bind(&payload_json)
        .bind(&now_str)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            r#"
            UPDATE instances
            SET last_job_id = ?1,
                updated_at = ?2
            WHERE id = ?3
            "#,
        )
        .bind(&job_id)
        .bind(&now_str)
        .bind(instance_id)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        Ok(JobSummary {
            id: job_id,
            kind: job_kind,
            node_id,
            instance_id: Some(InstanceId::new(instance_id)),
            status: JobStatus::Pending,
            idempotency_key: key.to_owned(),
            attempts: 0,
            error: None,
            result: None,
            created_at: now,
            started_at: None,
            finished_at: None,
        })
    }

    /// Atomically claims the oldest `pending` job for `node_id`, transitioning it to `running`,
    /// incrementing `attempts`, and setting `started_at`.
    ///
    /// Returns `Ok(None)` when no pending job exists for `node_id`.
    ///
    /// # Errors
    /// Returns [`StoreError`] on database or decoding failures.
    pub async fn claim_next_job_for_node(
        &self,
        node_id: NodeId,
        now: DateTime<Utc>,
    ) -> Result<Option<AgentJob>, StoreError> {
        let node_id_str = node_id.to_string();
        let now_str = format_timestamp(now);

        let mut tx = self.pool.begin().await?;

        let claimed_row = sqlx::query(
            r#"
            UPDATE jobs
            SET status = ?1,
                attempts = attempts + 1,
                started_at = ?2
            WHERE id = (
                SELECT id
                FROM jobs
                WHERE node_id = ?3 AND status = ?4
                ORDER BY created_at ASC, id ASC
                LIMIT 1
            )
            AND status = ?4
            RETURNING id, kind, node_id, instance_id, payload_json
            "#,
        )
        .bind(JobStatus::Running.as_str())
        .bind(&now_str)
        .bind(&node_id_str)
        .bind(JobStatus::Pending.as_str())
        .fetch_optional(&mut *tx)
        .await?;

        let Some(row) = claimed_row else {
            tx.commit().await?;
            return Ok(None);
        };

        let id: String = row.try_get("id")?;
        let kind_raw: String = row.try_get("kind")?;
        let kind = JobKind::from_str(&kind_raw).map_err(|err| StoreError::CorruptedRecord {
            message: err.to_string(),
        })?;
        let row_node_raw: String = row.try_get("node_id")?;
        let row_node_id = parse_uuid(&row_node_raw, "jobs.node_id")?;
        let instance_id: Option<String> = row.try_get("instance_id")?;
        let payload_json: String = row.try_get("payload_json")?;

        if let (JobKind::CreateInstance, Some(inst_id)) = (kind, instance_id.as_deref()) {
            sqlx::query(
                r#"
                UPDATE instances
                SET state = ?1,
                    status_text = ?2,
                    updated_at = ?3
                WHERE id = ?4 AND state = ?5
                "#,
            )
            .bind(InstanceState::Provisioning.as_str())
            .bind("provisioning container")
            .bind(&now_str)
            .bind(inst_id)
            .bind(InstanceState::Pending.as_str())
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;

        Ok(Some(AgentJob {
            id,
            kind,
            node_id: row_node_id,
            instance_id,
            payload_json,
        }))
    }

    /// Completes a `running` job reported by a node agent and applies resulting managed instance
    /// state transitions.
    ///
    /// On success:
    /// - `create_instance` confirms `managed = 1`, `desired_state = 'running'`, `state = 'running'`.
    /// - `start_instance` / `restart_instance` sets `desired_state = 'running'`, `state = 'running'`.
    /// - `stop_instance` sets `desired_state = 'stopped'`, `state = 'stopped'`, `health = 'unknown'`.
    /// - `delete_instance` and `archive_instance` set `desired_state = 'deleted'`, `state = 'deleting'`,
    ///   hiding the tombstone from [`Store::fleet_snapshot`].
    /// - `export_instance` leaves instance state unchanged and records only `last_job_id`.
    /// - `update_instance` updates `image`, `profile`, `spec_json`, increments `revision`, records
    ///   an `instance_revisions` entry, and refreshes/clears `version`/`image_digest`/`image_created_at`.
    ///
    /// # Errors
    /// Returns [`StoreError::JobNotFound`], [`StoreError::JobNodeMismatch`],
    /// [`StoreError::JobNotRunning`], or database errors.
    pub async fn complete_job(
        &self,
        job_id: &str,
        req: &JobResultRequest,
        now: DateTime<Utc>,
    ) -> Result<JobSummary, StoreError> {
        let now_str = format_timestamp(now);
        let mut tx = self.pool.begin().await?;

        let row = sqlx::query(
            r#"
            SELECT
                id, kind, node_id, instance_id, status, idempotency_key,
                payload_json, attempts, error, result_json, created_at, started_at, finished_at
            FROM jobs
            WHERE id = ?1
            "#,
        )
        .bind(job_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| StoreError::JobNotFound {
            job_id: job_id.to_owned(),
        })?;

        let existing = decode_job_summary(&row)?;
        let job_payload_raw: String = row.try_get("payload_json")?;
        if existing.node_id != req.node_id {
            return Err(StoreError::JobNodeMismatch {
                job_id: job_id.to_owned(),
                expected_node_id: existing.node_id,
                actual_node_id: req.node_id,
            });
        }

        if existing.status != JobStatus::Running {
            return Err(StoreError::JobNotRunning {
                job_id: job_id.to_owned(),
                status: existing.status,
            });
        }

        let final_status = JobStatus::from(req.status);
        let result_json = match &req.result {
            Some(value) => Some(serde_json::to_string(value)?),
            None => None,
        };
        let error_text = match req.status {
            JobResultStatus::Succeeded => None,
            JobResultStatus::Failed => req
                .error
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .or_else(|| Some("job execution failed".to_owned())),
        };

        sqlx::query(
            r#"
            UPDATE jobs
            SET status = ?1,
                result_json = ?2,
                error = ?3,
                finished_at = ?4
            WHERE id = ?5 AND status = ?6
            "#,
        )
        .bind(final_status.as_str())
        .bind(&result_json)
        .bind(&error_text)
        .bind(&now_str)
        .bind(job_id)
        .bind(JobStatus::Running.as_str())
        .execute(&mut *tx)
        .await?;

        let redacted_payload = if existing.kind == JobKind::CreateInstance {
            redact_create_job_payload(&job_payload_raw)
        } else {
            None
        };
        if let Some(redacted_payload) = redacted_payload {
            sqlx::query("UPDATE jobs SET payload_json = ?1 WHERE id = ?2")
                .bind(&redacted_payload)
                .bind(job_id)
                .execute(&mut *tx)
                .await?;
        }

        if let Some(inst_id) = &existing.instance_id {
            match req.status {
                JobResultStatus::Succeeded => match existing.kind {
                    JobKind::CreateInstance => {
                        let refreshed_version =
                            extract_result_string(req.result.as_ref(), "version");
                        let refreshed_digest =
                            extract_result_string(req.result.as_ref(), "image_digest");
                        let refreshed_created =
                            extract_result_string(req.result.as_ref(), "image_created_at");
                        sqlx::query(
                            r#"
                            UPDATE instances
                            SET managed = 1,
                                desired_state = ?1,
                                state = ?2,
                                status_text = ?3,
                                version = COALESCE(?4, version),
                                image_digest = COALESCE(?5, image_digest),
                                image_created_at = COALESCE(?6, image_created_at),
                                last_job_id = ?7,
                                updated_at = ?8
                            WHERE id = ?9
                            "#,
                        )
                        .bind(DESIRED_STATE_RUNNING)
                        .bind(InstanceState::Running.as_str())
                        .bind("created")
                        .bind(&refreshed_version)
                        .bind(&refreshed_digest)
                        .bind(&refreshed_created)
                        .bind(job_id)
                        .bind(&now_str)
                        .bind(inst_id.as_str())
                        .execute(&mut *tx)
                        .await?;
                    }
                    JobKind::StartInstance => {
                        let refreshed_version =
                            extract_result_string(req.result.as_ref(), "version");
                        let refreshed_digest =
                            extract_result_string(req.result.as_ref(), "image_digest");
                        let refreshed_created =
                            extract_result_string(req.result.as_ref(), "image_created_at");
                        sqlx::query(
                            r#"
                            UPDATE instances
                            SET desired_state = ?1,
                                state = ?2,
                                status_text = ?3,
                                version = COALESCE(?4, version),
                                image_digest = COALESCE(?5, image_digest),
                                image_created_at = COALESCE(?6, image_created_at),
                                last_job_id = ?7,
                                updated_at = ?8
                            WHERE id = ?9
                            "#,
                        )
                        .bind(DESIRED_STATE_RUNNING)
                        .bind(InstanceState::Running.as_str())
                        .bind("started")
                        .bind(&refreshed_version)
                        .bind(&refreshed_digest)
                        .bind(&refreshed_created)
                        .bind(job_id)
                        .bind(&now_str)
                        .bind(inst_id.as_str())
                        .execute(&mut *tx)
                        .await?;
                    }
                    JobKind::StopInstance => {
                        sqlx::query(
                            r#"
                            UPDATE instances
                            SET desired_state = ?1,
                                state = ?2,
                                health = ?3,
                                status_text = ?4,
                                last_job_id = ?5,
                                updated_at = ?6
                            WHERE id = ?7
                            "#,
                        )
                        .bind(DESIRED_STATE_STOPPED)
                        .bind(InstanceState::Stopped.as_str())
                        .bind(HealthStatus::Unknown.as_str())
                        .bind("stopped")
                        .bind(job_id)
                        .bind(&now_str)
                        .bind(inst_id.as_str())
                        .execute(&mut *tx)
                        .await?;
                    }
                    JobKind::RestartInstance => {
                        sqlx::query(
                            r#"
                            UPDATE instances
                            SET desired_state = ?1,
                                state = ?2,
                                status_text = ?3,
                                last_job_id = ?4,
                                updated_at = ?5
                            WHERE id = ?6
                            "#,
                        )
                        .bind(DESIRED_STATE_RUNNING)
                        .bind(InstanceState::Running.as_str())
                        .bind("restarted")
                        .bind(job_id)
                        .bind(&now_str)
                        .bind(inst_id.as_str())
                        .execute(&mut *tx)
                        .await?;
                    }
                    JobKind::DeleteInstance => {
                        sqlx::query(
                            r#"
                            UPDATE instances
                            SET desired_state = ?1,
                                state = ?2,
                                health = ?3,
                                status_text = ?4,
                                last_job_id = ?5,
                                updated_at = ?6
                            WHERE id = ?7
                            "#,
                        )
                        .bind(DESIRED_STATE_DELETED)
                        .bind(InstanceState::Deleting.as_str())
                        .bind(HealthStatus::Unknown.as_str())
                        .bind("deleted")
                        .bind(job_id)
                        .bind(&now_str)
                        .bind(inst_id.as_str())
                        .execute(&mut *tx)
                        .await?;
                    }
                    JobKind::ArchiveInstance => {
                        sqlx::query(
                            r#"
                            UPDATE instances
                            SET desired_state = ?1,
                                state = ?2,
                                health = ?3,
                                status_text = ?4,
                                last_job_id = ?5,
                                updated_at = ?6
                            WHERE id = ?7
                            "#,
                        )
                        .bind(DESIRED_STATE_DELETED)
                        .bind(InstanceState::Deleting.as_str())
                        .bind(HealthStatus::Unknown.as_str())
                        .bind("archived")
                        .bind(job_id)
                        .bind(&now_str)
                        .bind(inst_id.as_str())
                        .execute(&mut *tx)
                        .await?;
                    }
                    JobKind::ExportInstance => {
                        sqlx::query(
                            r#"
                            UPDATE instances
                            SET last_job_id = ?1,
                                updated_at = ?2
                            WHERE id = ?3
                            "#,
                        )
                        .bind(job_id)
                        .bind(&now_str)
                        .bind(inst_id.as_str())
                        .execute(&mut *tx)
                        .await?;
                    }
                    JobKind::UpdateInstance => {
                        let update_payload: UpdateInstanceJobPayload =
                            serde_json::from_str(&job_payload_raw)?;
                        let new_spec_json = serde_json::to_string(&update_payload.new_spec)?;
                        let refreshed_version =
                            extract_result_string(req.result.as_ref(), "version");
                        let refreshed_digest =
                            extract_result_string(req.result.as_ref(), "image_digest");
                        let refreshed_created =
                            extract_result_string(req.result.as_ref(), "image_created_at");

                        sqlx::query(
                            r#"
                            UPDATE instances
                            SET image = ?1,
                                profile = ?2,
                                spec_json = ?3,
                                revision = ?4,
                                desired_state = ?5,
                                state = ?6,
                                status_text = ?7,
                                version = ?8,
                                image_digest = ?9,
                                image_created_at = ?10,
                                last_job_id = ?11,
                                updated_at = ?12
                            WHERE id = ?13
                            "#,
                        )
                        .bind(&update_payload.new_spec.image)
                        .bind(update_payload.new_spec.profile.as_str())
                        .bind(&new_spec_json)
                        .bind(i64::from(update_payload.target_revision))
                        .bind(DESIRED_STATE_RUNNING)
                        .bind(InstanceState::Running.as_str())
                        .bind("updated")
                        .bind(&refreshed_version)
                        .bind(&refreshed_digest)
                        .bind(&refreshed_created)
                        .bind(job_id)
                        .bind(&now_str)
                        .bind(inst_id.as_str())
                        .execute(&mut *tx)
                        .await?;

                        sqlx::query(
                            r#"
                            INSERT OR REPLACE INTO instance_revisions (
                                instance_id, revision, spec_json, created_at
                            )
                            VALUES (?1, ?2, ?3, ?4)
                            "#,
                        )
                        .bind(inst_id.as_str())
                        .bind(i64::from(update_payload.target_revision))
                        .bind(&new_spec_json)
                        .bind(&now_str)
                        .execute(&mut *tx)
                        .await?;
                    }
                    JobKind::UpdateResources => {
                        let res_payload: UpdateResourcesJobPayload =
                            serde_json::from_str(&job_payload_raw)?;
                        let inst_spec_row =
                            sqlx::query("SELECT spec_json, revision FROM instances WHERE id = ?1")
                                .bind(inst_id.as_str())
                                .fetch_optional(&mut *tx)
                                .await?;

                        if let Some(spec_row) = inst_spec_row {
                            let spec_raw: Option<String> = spec_row.try_get("spec_json")?;
                            let current_rev_i64: i64 = spec_row.try_get("revision")?;
                            let current_rev = u32::try_from(current_rev_i64).unwrap_or(0);
                            let next_rev = res_payload
                                .target_revision
                                .max(current_rev.saturating_add(1));

                            if let Some(spec_str) =
                                spec_raw.as_deref().map(str::trim).filter(|s| !s.is_empty())
                            {
                                let current_spec: InstanceSpec = serde_json::from_str(spec_str)?;
                                let patch = UpdateInstanceResourcesRequest {
                                    memory_bytes: res_payload.memory_bytes,
                                    cpus: res_payload.cpus,
                                    shm_bytes: res_payload.shm_bytes,
                                    pids_limit: res_payload.pids_limit,
                                    disk_bytes: res_payload.disk_bytes,
                                };
                                let updated_spec = if patch.is_empty() {
                                    current_spec
                                } else {
                                    current_spec.with_resources(&patch)?
                                };
                                let updated_spec_json = serde_json::to_string(&updated_spec)?;

                                sqlx::query(
                                    r#"
                                    UPDATE instances
                                    SET spec_json = ?1,
                                        revision = ?2,
                                        last_job_id = ?3,
                                        updated_at = ?4
                                    WHERE id = ?5
                                    "#,
                                )
                                .bind(&updated_spec_json)
                                .bind(i64::from(next_rev))
                                .bind(job_id)
                                .bind(&now_str)
                                .bind(inst_id.as_str())
                                .execute(&mut *tx)
                                .await?;

                                sqlx::query(
                                    r#"
                                    INSERT OR REPLACE INTO instance_revisions (
                                        instance_id, revision, spec_json, created_at
                                    )
                                    VALUES (?1, ?2, ?3, ?4)
                                    "#,
                                )
                                .bind(inst_id.as_str())
                                .bind(i64::from(next_rev))
                                .bind(&updated_spec_json)
                                .bind(&now_str)
                                .execute(&mut *tx)
                                .await?;
                            }
                        }
                    }
                },
                JobResultStatus::Failed => {
                    if existing.kind == JobKind::CreateInstance {
                        sqlx::query(
                            r#"
                            UPDATE instances
                            SET state = ?1,
                                health = ?2,
                                status_text = ?3,
                                last_job_id = ?4,
                                updated_at = ?5
                            WHERE id = ?6
                            "#,
                        )
                        .bind(InstanceState::Failed.as_str())
                        .bind(HealthStatus::Unknown.as_str())
                        .bind(&error_text)
                        .bind(job_id)
                        .bind(&now_str)
                        .bind(inst_id.as_str())
                        .execute(&mut *tx)
                        .await?;
                    } else {
                        sqlx::query(
                            r#"
                            UPDATE instances
                            SET last_job_id = ?1,
                                updated_at = ?2
                            WHERE id = ?3
                            "#,
                        )
                        .bind(job_id)
                        .bind(&now_str)
                        .bind(inst_id.as_str())
                        .execute(&mut *tx)
                        .await?;
                    }
                }
            }
        }

        tx.commit().await?;

        Ok(JobSummary {
            id: existing.id,
            kind: existing.kind,
            node_id: existing.node_id,
            instance_id: existing.instance_id,
            status: final_status,
            idempotency_key: existing.idempotency_key,
            attempts: existing.attempts,
            error: error_text,
            result: req.result.clone(),
            created_at: existing.created_at,
            started_at: existing.started_at,
            finished_at: Some(now),
        })
    }

    /// Fetches a job summary by identifier, returning `Ok(None)` when absent.
    ///
    /// # Errors
    /// Returns [`StoreError`] on database or decoding failures.
    pub async fn get_job(&self, job_id: &str) -> Result<Option<JobSummary>, StoreError> {
        let row = sqlx::query(
            r#"
            SELECT
                id, kind, node_id, instance_id, status, idempotency_key,
                attempts, error, result_json, created_at, started_at, finished_at
            FROM jobs
            WHERE id = ?1
            "#,
        )
        .bind(job_id)
        .fetch_optional(&self.pool)
        .await?;

        match row {
            Some(r) => Ok(Some(decode_job_summary(&r)?)),
            None => Ok(None),
        }
    }

    /// Marks nodes whose `last_seen_at` is older than `now - stale_after` as `offline`.
    ///
    /// Returns the number of rows updated.
    ///
    /// # Errors
    /// Returns [`StoreError::Sqlx`] on database failures.
    pub async fn mark_stale_nodes(
        &self,
        now: DateTime<Utc>,
        stale_after: chrono::Duration,
    ) -> Result<u64, StoreError> {
        let cutoff = format_timestamp(now - stale_after);
        let now_str = format_timestamp(now);

        let result = sqlx::query(
            r#"
            UPDATE nodes
            SET status = ?1, updated_at = ?2
            WHERE status != ?1 AND last_seen_at <= ?3
            "#,
        )
        .bind(NodeStatus::Offline.as_str())
        .bind(&now_str)
        .bind(&cutoff)
        .execute(&self.pool)
        .await?;

        Ok(result.rows_affected())
    }

    /// Builds a deterministic [`FleetSnapshot`] after applying stale-node semantics.
    ///
    /// Nodes without a heartbeat for `stale_after` become [`NodeStatus::Offline`], and their
    /// instances report [`HealthStatus::Unknown`] (with previously `running` instances downgraded
    /// to [`InstanceState::Degraded`]) instead of remaining falsely healthy/running.
    /// Deleted managed tombstones (`managed = 1 AND desired_state = 'deleted'`) are omitted.
    ///
    /// # Errors
    /// Returns [`StoreError`] if querying or decoding stored records fails.
    pub async fn fleet_snapshot(
        &self,
        now: DateTime<Utc>,
        stale_after: chrono::Duration,
    ) -> Result<FleetSnapshot, StoreError> {
        let _ = self.mark_stale_nodes(now, stale_after).await?;

        let node_rows = sqlx::query(
            r#"
            SELECT
                id, name, status, last_seen_at, cpu_count, memory_total_bytes,
                disk_available_bytes, podman_version, agent_version, platform_json,
                hardware_json
            FROM nodes
            ORDER BY name ASC, id ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        let latest_metric_rows = sqlx::query(
            r#"
            SELECT
                nm.node_id, nm.sampled_at, nm.cpu_percent, nm.load1,
                nm.memory_used_bytes, nm.memory_total_bytes,
                nm.swap_used_bytes, nm.swap_total_bytes,
                nm.disk_used_bytes, nm.disk_total_bytes,
                nm.gpus_json
            FROM node_metrics nm
            INNER JOIN (
                SELECT node_id, MAX(sampled_at) AS max_sampled_at
                FROM node_metrics
                GROUP BY node_id
            ) latest
                ON nm.node_id = latest.node_id
               AND nm.sampled_at = latest.max_sampled_at
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        let mut latest_metrics_by_node: BTreeMap<NodeId, NodeMetricSample> = BTreeMap::new();
        for row in latest_metric_rows {
            let node_id_raw: String = row.try_get("node_id")?;
            let node_id = parse_uuid(&node_id_raw, "node_metrics.node_id")?;
            latest_metrics_by_node.insert(node_id, decode_node_metric_sample(&row)?);
        }

        let mut nodes = Vec::with_capacity(node_rows.len());
        let mut offline_node_ids = HashSet::new();

        for row in node_rows {
            let id_raw: String = row.try_get("id")?;
            let id = parse_uuid(&id_raw, "nodes.id")?;

            let last_seen_raw: String = row.try_get("last_seen_at")?;
            let last_seen_at = parse_timestamp(&last_seen_raw)?;

            let status_raw: String = row.try_get("status")?;
            let stored_status =
                NodeStatus::from_str(&status_raw).map_err(|err| StoreError::CorruptedRecord {
                    message: err.to_string(),
                })?;

            let is_stale = now.signed_duration_since(last_seen_at) >= stale_after;
            let status = if is_stale {
                NodeStatus::Offline
            } else {
                stored_status
            };

            if status == NodeStatus::Offline {
                offline_node_ids.insert(id);
            }

            let cpu_i64: i64 = row.try_get("cpu_count")?;
            let mem_i64: i64 = row.try_get("memory_total_bytes")?;
            let disk_i64: Option<i64> = row.try_get("disk_available_bytes")?;
            let platform_raw: Option<String> = row.try_get("platform_json")?;
            let platform: Option<PlatformCapabilities> = match platform_raw {
                Some(raw) if !raw.trim().is_empty() => Some(serde_json::from_str(&raw)?),
                _ => None,
            };
            let hardware_raw: Option<String> = row.try_get("hardware_json")?;
            let hardware: NodeHardware = match hardware_raw {
                Some(raw) if !raw.trim().is_empty() => serde_json::from_str(&raw)?,
                _ => NodeHardware::default(),
            };
            let latest_metrics = latest_metrics_by_node.remove(&id);

            nodes.push(NodeSummary {
                id,
                name: row.try_get("name")?,
                status,
                last_seen_at,
                cpu_count: u32::try_from(cpu_i64).unwrap_or(0),
                memory_total_bytes: u64::try_from(mem_i64).unwrap_or(0),
                disk_available_bytes: disk_i64.and_then(|v| u64::try_from(v).ok()),
                podman_version: row.try_get("podman_version")?,
                agent_version: row.try_get("agent_version")?,
                platform,
                hardware,
                latest_metrics,
            });
        }

        let instance_rows = sqlx::query(
            r#"
            SELECT
                id, node_id, name, image, state, health, url, status_text, ports_json,
                managed, desired_state, spec_json, revision, last_job_id,
                profile, version, image_digest, image_created_at, desktop_status_json,
                updated_at
            FROM instances
            WHERE NOT (managed != 0 AND desired_state = ?1)
            ORDER BY node_id ASC, name ASC, id ASC
            "#,
        )
        .bind(DESIRED_STATE_DELETED)
        .fetch_all(&self.pool)
        .await?;

        let mut instances = Vec::with_capacity(instance_rows.len());
        for row in instance_rows {
            let node_id_raw: String = row.try_get("node_id")?;
            let node_id = parse_uuid(&node_id_raw, "instances.node_id")?;
            let node_offline = offline_node_ids.contains(&node_id);
            instances.push(decode_instance_summary(&row, node_offline)?);
        }

        nodes.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        instances.sort_by(|a, b| {
            a.node_id
                .cmp(&b.node_id)
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.id.cmp(&b.id))
        });

        let summary = FleetSummary {
            total_nodes: nodes.len(),
            online_nodes: nodes
                .iter()
                .filter(|n| n.status == NodeStatus::Online)
                .count(),
            offline_nodes: nodes
                .iter()
                .filter(|n| n.status == NodeStatus::Offline)
                .count(),
            total_instances: instances.len(),
            running_instances: instances
                .iter()
                .filter(|i| i.state == InstanceState::Running)
                .count(),
            degraded_instances: instances
                .iter()
                .filter(|i| matches!(i.state, InstanceState::Degraded | InstanceState::Failed))
                .count(),
        };

        Ok(FleetSnapshot {
            generated_at: now,
            summary,
            nodes,
            instances,
        })
    }

    /// Returns `true` if a node with identifier `node_id` exists in inventory.
    ///
    /// # Errors
    /// Returns [`StoreError::Sqlx`] on database failures.
    pub async fn node_exists(&self, node_id: NodeId) -> Result<bool, StoreError> {
        let found: Option<i64> = sqlx::query_scalar("SELECT 1 FROM nodes WHERE id = ?1 LIMIT 1")
            .bind(node_id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        Ok(found.is_some())
    }

    /// Fetches stored host metric samples for `node_id` with `sampled_at >= since`, ordered
    /// chronologically ascending.
    ///
    /// # Errors
    /// Returns [`StoreError`] on database or decoding failures.
    pub async fn node_metrics_since(
        &self,
        node_id: NodeId,
        since: DateTime<Utc>,
    ) -> Result<Vec<NodeMetricSample>, StoreError> {
        let since_str = format_timestamp(since);
        let rows = sqlx::query(
            r#"
            SELECT
                sampled_at, cpu_percent, load1,
                memory_used_bytes, memory_total_bytes,
                swap_used_bytes, swap_total_bytes,
                disk_used_bytes, disk_total_bytes,
                gpus_json
            FROM node_metrics
            WHERE node_id = ?1 AND sampled_at >= ?2
            ORDER BY sampled_at ASC
            "#,
        )
        .bind(node_id.to_string())
        .bind(&since_str)
        .fetch_all(&self.pool)
        .await?;

        let mut samples = Vec::with_capacity(rows.len());
        for row in rows {
            samples.push(decode_node_metric_sample(&row)?);
        }
        Ok(samples)
    }

    /// Persists a newly created admin session storing only the SHA-256 hash of the session token.
    ///
    /// # Errors
    /// Returns [`StoreError::Sqlx`] on database failures.
    pub async fn create_session(
        &self,
        input: &NewSessionInput,
    ) -> Result<SessionRecord, StoreError> {
        let created_str = format_timestamp(input.created_at);
        let expires_str = format_timestamp(input.expires_at);

        sqlx::query(
            r#"
            INSERT INTO admin_sessions (
                id, token_hash, user, role, created_at, expires_at, revoked_at, last_seen_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7)
            "#,
        )
        .bind(&input.id)
        .bind(&input.token_hash)
        .bind(&input.user)
        .bind(input.role.as_str())
        .bind(&created_str)
        .bind(&expires_str)
        .bind(&created_str)
        .execute(&self.pool)
        .await?;

        Ok(SessionRecord {
            id: input.id.clone(),
            token_hash: input.token_hash.clone(),
            user: input.user.clone(),
            role: input.role,
            created_at: input.created_at,
            expires_at: input.expires_at,
            revoked_at: None,
            last_seen_at: input.created_at,
        })
    }

    /// Looks up a session by its SHA-256 token hash, enforces non-revocation, absolute TTL, and
    /// idle TTL, and updates `last_seen_at = now` on success.
    ///
    /// Returns `Ok(None)` when no session matches or the session is revoked, expired, or idle-expired.
    ///
    /// # Errors
    /// Returns [`StoreError`] on database or decoding failures.
    pub async fn validate_and_touch_session(
        &self,
        token_hash: &str,
        now: DateTime<Utc>,
        idle_ttl: chrono::Duration,
    ) -> Result<Option<SessionRecord>, StoreError> {
        let row = sqlx::query(
            r#"
            SELECT id, token_hash, user, role, created_at, expires_at, revoked_at, last_seen_at
            FROM admin_sessions
            WHERE token_hash = ?1
            "#,
        )
        .bind(token_hash)
        .fetch_optional(&self.pool)
        .await?;

        let Some(row) = row else {
            return Ok(None);
        };

        let mut session = decode_session_record(&row)?;
        if session.revoked_at.is_some() {
            return Ok(None);
        }
        if now >= session.expires_at {
            return Ok(None);
        }
        if now.signed_duration_since(session.last_seen_at) >= idle_ttl {
            return Ok(None);
        }

        let now_str = format_timestamp(now);
        let updated = sqlx::query(
            r#"
            UPDATE admin_sessions
            SET last_seen_at = ?1
            WHERE id = ?2 AND revoked_at IS NULL
            "#,
        )
        .bind(&now_str)
        .bind(&session.id)
        .execute(&self.pool)
        .await?;

        if updated.rows_affected() == 0 {
            return Ok(None);
        }

        session.last_seen_at = now;
        Ok(Some(session))
    }

    /// Fetches a session record by its identifier, returning `Ok(None)` when absent.
    ///
    /// # Errors
    /// Returns [`StoreError`] on database or decoding failures.
    pub async fn get_session_by_id(
        &self,
        session_id: &str,
    ) -> Result<Option<SessionRecord>, StoreError> {
        let row = sqlx::query(
            r#"
            SELECT id, token_hash, user, role, created_at, expires_at, revoked_at, last_seen_at
            FROM admin_sessions
            WHERE id = ?1
            "#,
        )
        .bind(session_id)
        .fetch_optional(&self.pool)
        .await?;

        match row {
            Some(r) => Ok(Some(decode_session_record(&r)?)),
            None => Ok(None),
        }
    }

    /// Updates a session's `last_seen_at` timestamp explicitly (primarily for deterministic idle
    /// expiration testing).
    ///
    /// # Errors
    /// Returns [`StoreError::SessionNotFound`] if the session does not exist, or database errors.
    pub async fn set_session_last_seen(
        &self,
        session_id: &str,
        last_seen_at: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let ts = format_timestamp(last_seen_at);
        let res = sqlx::query("UPDATE admin_sessions SET last_seen_at = ?1 WHERE id = ?2")
            .bind(&ts)
            .bind(session_id)
            .execute(&self.pool)
            .await?;
        if res.rows_affected() == 0 {
            return Err(StoreError::SessionNotFound {
                session_id: session_id.to_owned(),
            });
        }
        Ok(())
    }

    /// Updates a session's `expires_at` timestamp explicitly (primarily for deterministic absolute
    /// expiration testing).
    ///
    /// # Errors
    /// Returns [`StoreError::SessionNotFound`] if the session does not exist, or database errors.
    pub async fn set_session_expires_at(
        &self,
        session_id: &str,
        expires_at: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let ts = format_timestamp(expires_at);
        let res = sqlx::query("UPDATE admin_sessions SET expires_at = ?1 WHERE id = ?2")
            .bind(&ts)
            .bind(session_id)
            .execute(&self.pool)
            .await?;
        if res.rows_affected() == 0 {
            return Err(StoreError::SessionNotFound {
                session_id: session_id.to_owned(),
            });
        }
        Ok(())
    }

    /// Revokes an admin session by its identifier, returning `true` if newly revoked or `false` if
    /// already revoked.
    ///
    /// # Errors
    /// Returns [`StoreError::SessionNotFound`] when no session matches `session_id`, or database
    /// errors.
    pub async fn revoke_session_by_id(
        &self,
        session_id: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, StoreError> {
        let existing = sqlx::query("SELECT revoked_at FROM admin_sessions WHERE id = ?1")
            .bind(session_id)
            .fetch_optional(&self.pool)
            .await?;

        let Some(row) = existing else {
            return Err(StoreError::SessionNotFound {
                session_id: session_id.to_owned(),
            });
        };

        let revoked_at: Option<String> = row.try_get("revoked_at")?;
        if revoked_at.is_some() {
            return Ok(false);
        }

        let now_str = format_timestamp(now);
        let res = sqlx::query(
            "UPDATE admin_sessions SET revoked_at = ?1 WHERE id = ?2 AND revoked_at IS NULL",
        )
        .bind(&now_str)
        .bind(session_id)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() > 0)
    }

    /// Revokes an admin session by its SHA-256 token hash (used during login token rotation).
    ///
    /// Returns `true` if an active session was revoked.
    ///
    /// # Errors
    /// Returns [`StoreError::Sqlx`] on database failures.
    pub async fn revoke_session_by_hash(
        &self,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, StoreError> {
        let now_str = format_timestamp(now);
        let res = sqlx::query(
            "UPDATE admin_sessions SET revoked_at = ?1 WHERE token_hash = ?2 AND revoked_at IS NULL",
        )
        .bind(&now_str)
        .bind(token_hash)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() > 0)
    }

    /// Inserts or updates a local DB user in `admin_users`.
    ///
    /// `password_hash` must already be hashed (for example via [`crate::crypto::hash_password`]);
    /// plaintext passwords must never be passed here.
    ///
    /// # Errors
    /// Returns [`StoreError::Sqlx`] on database failures.
    pub async fn upsert_user(
        &self,
        username: &str,
        password_hash: &str,
        role: Role,
        disabled: bool,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let now_str = format_timestamp(now);
        let disabled_i64 = i64::from(disabled);

        sqlx::query(
            r#"
            INSERT INTO admin_users (username, password_hash, role, disabled, created_at, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(username) DO UPDATE SET
                password_hash = excluded.password_hash,
                role = excluded.role,
                disabled = excluded.disabled,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(username.trim())
        .bind(password_hash)
        .bind(role.as_str())
        .bind(disabled_i64)
        .bind(&now_str)
        .bind(&now_str)
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    /// Fetches an enabled (`disabled = 0`) user from `admin_users`.
    ///
    /// # Errors
    /// Returns [`StoreError`] on database or decoding failures.
    pub async fn get_active_user(
        &self,
        username: &str,
    ) -> Result<Option<AdminUserRecord>, StoreError> {
        let row = sqlx::query(
            r#"
            SELECT username, password_hash, role, disabled, created_at, updated_at
            FROM admin_users
            WHERE username = ?1 AND disabled = 0
            "#,
        )
        .bind(username)
        .fetch_optional(&self.pool)
        .await?;

        let Some(row) = row else {
            return Ok(None);
        };

        let role_raw: String = row.try_get("role")?;
        let role = Role::from_str(&role_raw).map_err(|err| StoreError::CorruptedRecord {
            message: err.to_string(),
        })?;
        let disabled_i64: i64 = row.try_get("disabled")?;
        let created_raw: String = row.try_get("created_at")?;
        let updated_raw: String = row.try_get("updated_at")?;

        Ok(Some(AdminUserRecord {
            username: row.try_get("username")?,
            password_hash: row.try_get("password_hash")?,
            role,
            disabled: disabled_i64 != 0,
            created_at: parse_timestamp(&created_raw)?,
            updated_at: parse_timestamp(&updated_raw)?,
        }))
    }

    /// Appends an immutable security or mutation audit record into `audit_events`.
    ///
    /// # Errors
    /// Returns [`StoreError`] on JSON serialization or database failures.
    pub async fn insert_audit_event(
        &self,
        event: &AuditEventInput,
    ) -> Result<AuditEvent, StoreError> {
        let at_str = format_timestamp(event.at);
        let role_str = event.role.map(Role::as_str);
        let details_json = match &event.details {
            Some(value) => Some(serde_json::to_string(value)?),
            None => None,
        };

        let res = sqlx::query(
            r#"
            INSERT INTO audit_events (at, actor, role, action, target, outcome, ip, details_json)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            "#,
        )
        .bind(&at_str)
        .bind(&event.actor)
        .bind(role_str)
        .bind(&event.action)
        .bind(&event.target)
        .bind(event.outcome.as_str())
        .bind(&event.ip)
        .bind(&details_json)
        .execute(&self.pool)
        .await?;

        Ok(AuditEvent {
            id: res.last_insert_rowid(),
            at: event.at,
            actor: event.actor.clone(),
            role: event.role,
            action: event.action.clone(),
            target: event.target.clone(),
            outcome: event.outcome,
            ip: event.ip.clone(),
            details: event.details.clone(),
        })
    }

    /// Queries audit events matching `filter`, ordered newest-first (`at DESC, id DESC`).
    ///
    /// # Errors
    /// Returns [`StoreError`] on database or decoding failures.
    pub async fn list_audit_events(
        &self,
        filter: &AuditFilter,
    ) -> Result<AuditLogResponse, StoreError> {
        let since_str = filter.since.map(format_timestamp);
        let outcome_str = filter.outcome.map(AuditOutcome::as_str);
        let limit_i64 = i64::from(filter.limit);
        let offset_i64 = i64::try_from(filter.offset).unwrap_or(i64::MAX);

        let total_i64: i64 = sqlx::query_scalar(
            r#"
            SELECT COUNT(*)
            FROM audit_events
            WHERE (?1 IS NULL OR at >= ?1)
              AND (?2 IS NULL OR actor = ?2)
              AND (?3 IS NULL OR action = ?3)
              AND (?4 IS NULL OR outcome = ?4)
            "#,
        )
        .bind(&since_str)
        .bind(&filter.actor)
        .bind(&filter.action)
        .bind(outcome_str)
        .fetch_one(&self.pool)
        .await?;

        let rows = sqlx::query(
            r#"
            SELECT id, at, actor, role, action, target, outcome, ip, details_json
            FROM audit_events
            WHERE (?1 IS NULL OR at >= ?1)
              AND (?2 IS NULL OR actor = ?2)
              AND (?3 IS NULL OR action = ?3)
              AND (?4 IS NULL OR outcome = ?4)
            ORDER BY at DESC, id DESC
            LIMIT ?5 OFFSET ?6
            "#,
        )
        .bind(&since_str)
        .bind(&filter.actor)
        .bind(&filter.action)
        .bind(outcome_str)
        .bind(limit_i64)
        .bind(offset_i64)
        .fetch_all(&self.pool)
        .await?;

        let mut events = Vec::with_capacity(rows.len());
        for row in rows {
            events.push(decode_audit_event(&row)?);
        }

        Ok(AuditLogResponse {
            events,
            limit: filter.limit,
            offset: filter.offset,
            total: u64::try_from(total_i64).unwrap_or(0),
        })
    }

    /// Creates a new active per-node agent credential storing only `secret_hash` (lowercase hex
    /// SHA-256 of the raw token).
    ///
    /// Rejects creation with [`StoreError::NodeCredentialAlreadyExists`] if `node_id` already has
    /// an active credential; callers should use [`Self::rotate_node_credential`] or revoke first.
    ///
    /// # Errors
    /// Returns [`StoreError::NodeCredentialAlreadyExists`] or database errors.
    pub async fn create_node_credential(
        &self,
        node_id: NodeId,
        token_id: &str,
        secret_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<NodeCredentialSummary, StoreError> {
        let node_id_str = node_id.to_string();
        let now_str = format_timestamp(now);
        let mut tx = self.pool.begin().await?;

        let existing_active: Option<String> = sqlx::query_scalar(
            r#"
            SELECT id
            FROM agent_node_credentials
            WHERE node_id = ?1 AND status = ?2
            LIMIT 1
            "#,
        )
        .bind(&node_id_str)
        .bind(NodeCredentialStatus::Active.as_str())
        .fetch_optional(&mut *tx)
        .await?;

        if existing_active.is_some() {
            return Err(StoreError::NodeCredentialAlreadyExists { node_id });
        }

        sqlx::query(
            r#"
            INSERT INTO agent_node_credentials (
                id, node_id, secret_hash, status, created_at, rotated_at, revoked_at, last_used_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL, NULL)
            "#,
        )
        .bind(token_id)
        .bind(&node_id_str)
        .bind(secret_hash)
        .bind(NodeCredentialStatus::Active.as_str())
        .bind(&now_str)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        Ok(NodeCredentialSummary {
            id: token_id.to_owned(),
            node_id,
            status: NodeCredentialStatus::Active,
            created_at: now,
            rotated_at: None,
            revoked_at: None,
            last_used_at: None,
        })
    }

    /// Atomically revokes all currently active credentials for `node_id` and inserts a fresh
    /// active credential storing only `new_secret_hash`.
    ///
    /// Returns `(new_summary, revoked_count)`.
    ///
    /// # Errors
    /// Returns [`StoreError::NodeCredentialNotFound`] if `node_id` has no active credential to
    /// rotate, or database errors.
    pub async fn rotate_node_credential(
        &self,
        node_id: NodeId,
        new_token_id: &str,
        new_secret_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<(NodeCredentialSummary, u64), StoreError> {
        let node_id_str = node_id.to_string();
        let now_str = format_timestamp(now);
        let mut tx = self.pool.begin().await?;

        let revoked = sqlx::query(
            r#"
            UPDATE agent_node_credentials
            SET status = ?1,
                rotated_at = ?2,
                revoked_at = COALESCE(revoked_at, ?2)
            WHERE node_id = ?3 AND status = ?4
            "#,
        )
        .bind(NodeCredentialStatus::Revoked.as_str())
        .bind(&now_str)
        .bind(&node_id_str)
        .bind(NodeCredentialStatus::Active.as_str())
        .execute(&mut *tx)
        .await?;

        let revoked_count = revoked.rows_affected();
        if revoked_count == 0 {
            return Err(StoreError::NodeCredentialNotFound { node_id });
        }

        sqlx::query(
            r#"
            INSERT INTO agent_node_credentials (
                id, node_id, secret_hash, status, created_at, rotated_at, revoked_at, last_used_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, NULL)
            "#,
        )
        .bind(new_token_id)
        .bind(&node_id_str)
        .bind(new_secret_hash)
        .bind(NodeCredentialStatus::Active.as_str())
        .bind(&now_str)
        .bind(&now_str)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        Ok((
            NodeCredentialSummary {
                id: new_token_id.to_owned(),
                node_id,
                status: NodeCredentialStatus::Active,
                created_at: now,
                rotated_at: Some(now),
                revoked_at: None,
                last_used_at: None,
            },
            revoked_count,
        ))
    }

    /// Revokes all active per-node agent credentials for `node_id`.
    ///
    /// Returns the number of previously active credentials transitioned to `revoked` (0 when
    /// credentials existed for `node_id` but were already revoked).
    ///
    /// # Errors
    /// Returns [`StoreError::NodeCredentialNotFound`] when no credentials exist for `node_id`, or
    /// database errors.
    pub async fn revoke_node_credentials(
        &self,
        node_id: NodeId,
        now: DateTime<Utc>,
    ) -> Result<u64, StoreError> {
        let node_id_str = node_id.to_string();
        let now_str = format_timestamp(now);
        let mut tx = self.pool.begin().await?;

        let total_rows: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM agent_node_credentials WHERE node_id = ?1")
                .bind(&node_id_str)
                .fetch_one(&mut *tx)
                .await?;

        if total_rows == 0 {
            return Err(StoreError::NodeCredentialNotFound { node_id });
        }

        let res = sqlx::query(
            r#"
            UPDATE agent_node_credentials
            SET status = ?1,
                revoked_at = COALESCE(revoked_at, ?2)
            WHERE node_id = ?3 AND status = ?4
            "#,
        )
        .bind(NodeCredentialStatus::Revoked.as_str())
        .bind(&now_str)
        .bind(&node_id_str)
        .bind(NodeCredentialStatus::Active.as_str())
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(res.rows_affected())
    }

    /// Lists credential metadata for `node_id` ordered newest-first without selecting `secret_hash`.
    ///
    /// # Errors
    /// Returns [`StoreError`] on database or decoding failures.
    pub async fn list_node_credentials(
        &self,
        node_id: NodeId,
    ) -> Result<Vec<NodeCredentialSummary>, StoreError> {
        let rows = sqlx::query(
            r#"
            SELECT id, node_id, status, created_at, rotated_at, revoked_at, last_used_at
            FROM agent_node_credentials
            WHERE node_id = ?1
            ORDER BY created_at DESC, id DESC
            "#,
        )
        .bind(node_id.to_string())
        .fetch_all(&self.pool)
        .await?;

        let mut list = Vec::with_capacity(rows.len());
        for row in rows {
            list.push(decode_node_credential_summary(&row)?);
        }
        Ok(list)
    }

    /// Fetches all `active` credential records (including `secret_hash`) for `node_id` for HMAC
    /// verification.
    ///
    /// # Errors
    /// Returns [`StoreError`] on database or decoding failures.
    pub async fn list_active_node_credentials(
        &self,
        node_id: NodeId,
    ) -> Result<Vec<NodeCredentialRecord>, StoreError> {
        let rows = sqlx::query(
            r#"
            SELECT
                id, node_id, secret_hash, status, created_at, rotated_at, revoked_at, last_used_at
            FROM agent_node_credentials
            WHERE node_id = ?1 AND status = ?2
            ORDER BY created_at DESC, id DESC
            "#,
        )
        .bind(node_id.to_string())
        .bind(NodeCredentialStatus::Active.as_str())
        .fetch_all(&self.pool)
        .await?;

        let mut list = Vec::with_capacity(rows.len());
        for row in rows {
            list.push(decode_node_credential_record(&row)?);
        }
        Ok(list)
    }

    /// Returns `true` if `node_id` has at least one `revoked` credential row (used for diagnostic
    /// audit classification when no active credential exists).
    ///
    /// # Errors
    /// Returns [`StoreError::Sqlx`] on database failures.
    pub async fn has_revoked_node_credential(&self, node_id: NodeId) -> Result<bool, StoreError> {
        let found: Option<i64> = sqlx::query_scalar(
            r#"
            SELECT 1
            FROM agent_node_credentials
            WHERE node_id = ?1 AND status = ?2
            LIMIT 1
            "#,
        )
        .bind(node_id.to_string())
        .bind(NodeCredentialStatus::Revoked.as_str())
        .fetch_optional(&self.pool)
        .await?;
        Ok(found.is_some())
    }

    /// Updates `last_used_at` for an authenticated credential record.
    ///
    /// # Errors
    /// Returns [`StoreError::Sqlx`] on database failures.
    pub async fn touch_node_credential_last_used(
        &self,
        token_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let now_str = format_timestamp(now);
        sqlx::query("UPDATE agent_node_credentials SET last_used_at = ?1 WHERE id = ?2")
            .bind(&now_str)
            .bind(token_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

fn decode_node_credential_summary(row: &SqliteRow) -> Result<NodeCredentialSummary, StoreError> {
    let node_id_raw: String = row.try_get("node_id")?;
    let node_id = parse_uuid(&node_id_raw, "agent_node_credentials.node_id")?;
    let status_raw: String = row.try_get("status")?;
    let status =
        NodeCredentialStatus::from_str(&status_raw).map_err(|err| StoreError::CorruptedRecord {
            message: err.to_string(),
        })?;
    let created_raw: String = row.try_get("created_at")?;
    let rotated_raw: Option<String> = row.try_get("rotated_at")?;
    let revoked_raw: Option<String> = row.try_get("revoked_at")?;
    let last_used_raw: Option<String> = row.try_get("last_used_at")?;

    Ok(NodeCredentialSummary {
        id: row.try_get("id")?,
        node_id,
        status,
        created_at: parse_timestamp(&created_raw)?,
        rotated_at: parse_optional_timestamp(rotated_raw.as_deref())?,
        revoked_at: parse_optional_timestamp(revoked_raw.as_deref())?,
        last_used_at: parse_optional_timestamp(last_used_raw.as_deref())?,
    })
}

fn decode_node_credential_record(row: &SqliteRow) -> Result<NodeCredentialRecord, StoreError> {
    let summary = decode_node_credential_summary(row)?;
    Ok(NodeCredentialRecord {
        id: summary.id,
        node_id: summary.node_id,
        secret_hash: row.try_get("secret_hash")?,
        status: summary.status,
        created_at: summary.created_at,
        rotated_at: summary.rotated_at,
        revoked_at: summary.revoked_at,
        last_used_at: summary.last_used_at,
    })
}

fn parse_optional_timestamp(raw: Option<&str>) -> Result<Option<DateTime<Utc>>, StoreError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(value) => Ok(Some(parse_timestamp(value)?)),
        None => Ok(None),
    }
}

fn decode_session_record(row: &SqliteRow) -> Result<SessionRecord, StoreError> {
    let role_raw: String = row.try_get("role")?;
    let role = Role::from_str(&role_raw).map_err(|err| StoreError::CorruptedRecord {
        message: err.to_string(),
    })?;
    let created_raw: String = row.try_get("created_at")?;
    let expires_raw: String = row.try_get("expires_at")?;
    let revoked_raw: Option<String> = row.try_get("revoked_at")?;
    let last_seen_raw: String = row.try_get("last_seen_at")?;

    let revoked_at = match revoked_raw {
        Some(raw) if !raw.trim().is_empty() => Some(parse_timestamp(&raw)?),
        _ => None,
    };

    Ok(SessionRecord {
        id: row.try_get("id")?,
        token_hash: row.try_get("token_hash")?,
        user: row.try_get("user")?,
        role,
        created_at: parse_timestamp(&created_raw)?,
        expires_at: parse_timestamp(&expires_raw)?,
        revoked_at,
        last_seen_at: parse_timestamp(&last_seen_raw)?,
    })
}

fn decode_audit_event(row: &SqliteRow) -> Result<AuditEvent, StoreError> {
    let at_raw: String = row.try_get("at")?;
    let role_raw: Option<String> = row.try_get("role")?;
    let role = match role_raw {
        Some(raw) if !raw.trim().is_empty() => {
            Some(
                Role::from_str(&raw).map_err(|err| StoreError::CorruptedRecord {
                    message: err.to_string(),
                })?,
            )
        }
        _ => None,
    };
    let outcome_raw: String = row.try_get("outcome")?;
    let outcome =
        AuditOutcome::from_str(&outcome_raw).map_err(|err| StoreError::CorruptedRecord {
            message: err.to_string(),
        })?;
    let details_raw: Option<String> = row.try_get("details_json")?;
    let details = match details_raw {
        Some(raw) if !raw.trim().is_empty() => Some(serde_json::from_str(&raw)?),
        _ => None,
    };

    Ok(AuditEvent {
        id: row.try_get("id")?,
        at: parse_timestamp(&at_raw)?,
        actor: row.try_get("actor")?,
        role,
        action: row.try_get("action")?,
        target: row.try_get("target")?,
        outcome,
        ip: row.try_get("ip")?,
        details,
    })
}

fn decode_node_metric_sample(row: &SqliteRow) -> Result<NodeMetricSample, StoreError> {
    let sampled_at_raw: String = row.try_get("sampled_at")?;
    let sampled_at = parse_timestamp(&sampled_at_raw)?;
    let cpu_percent: f64 = row.try_get("cpu_percent")?;
    let load1: f64 = row.try_get("load1")?;
    let memory_used_i64: i64 = row.try_get("memory_used_bytes")?;
    let memory_total_i64: i64 = row.try_get("memory_total_bytes")?;
    let swap_used_i64: i64 = row.try_get("swap_used_bytes")?;
    let swap_total_i64: i64 = row.try_get("swap_total_bytes")?;
    let disk_used_i64: i64 = row.try_get("disk_used_bytes")?;
    let disk_total_i64: i64 = row.try_get("disk_total_bytes")?;
    let gpus_raw: String = row.try_get("gpus_json")?;
    let gpus: Vec<NodeGpuMetric> = if gpus_raw.trim().is_empty() {
        Vec::new()
    } else {
        serde_json::from_str(&gpus_raw)?
    };

    Ok(NodeMetricSample {
        sampled_at,
        cpu_percent,
        load1,
        memory_used_bytes: u64::try_from(memory_used_i64).unwrap_or(0),
        memory_total_bytes: u64::try_from(memory_total_i64).unwrap_or(0),
        swap_used_bytes: u64::try_from(swap_used_i64).unwrap_or(0),
        swap_total_bytes: u64::try_from(swap_total_i64).unwrap_or(0),
        disk_used_bytes: u64::try_from(disk_used_i64).unwrap_or(0),
        disk_total_bytes: u64::try_from(disk_total_i64).unwrap_or(0),
        gpus,
    })
}

fn decode_instance_summary(
    row: &SqliteRow,
    node_offline: bool,
) -> Result<InstanceSummary, StoreError> {
    let id_raw: String = row.try_get("id")?;
    let node_id_raw: String = row.try_get("node_id")?;
    let node_id: NodeId = parse_uuid(&node_id_raw, "instances.node_id")?;

    let state_raw: String = row.try_get("state")?;
    let mut state =
        InstanceState::from_str(&state_raw).map_err(|err| StoreError::CorruptedRecord {
            message: err.to_string(),
        })?;

    let health_raw: String = row.try_get("health")?;
    let mut health =
        HealthStatus::from_str(&health_raw).map_err(|err| StoreError::CorruptedRecord {
            message: err.to_string(),
        })?;

    let mut status_text: Option<String> = row.try_get("status_text")?;

    if node_offline {
        health = HealthStatus::Unknown;
        if state == InstanceState::Running {
            state = InstanceState::Degraded;
        }
        status_text = Some("node offline (stale heartbeat)".to_owned());
    }

    let ports_raw: String = row.try_get("ports_json")?;
    let ports: Vec<PortMapping> = if ports_raw.trim().is_empty() {
        Vec::new()
    } else {
        serde_json::from_str(&ports_raw)?
    };

    let managed_i64: i64 = row.try_get("managed")?;
    let desired_state: Option<String> = row.try_get("desired_state")?;
    let spec_raw: Option<String> = row.try_get("spec_json")?;
    let revision_i64: i64 = row.try_get("revision")?;
    let last_job_id: Option<String> = row.try_get("last_job_id")?;

    let profile_raw: Option<String> = row.try_get("profile")?;
    let profile = resolve_instance_profile(profile_raw.as_deref(), spec_raw.as_deref());
    let version: Option<String> = row.try_get("version")?;
    let expected_version = spec_raw.as_deref().and_then(expected_version_from_spec);
    let version_drift = version
        .as_deref()
        .zip(expected_version.as_deref())
        .map(|(actual, expected)| actual != expected);
    let image_digest: Option<String> = row.try_get("image_digest")?;
    let image_created_at: Option<String> = row.try_get("image_created_at")?;
    let desktop_status_raw: Option<String> = row.try_get("desktop_status_json")?;
    let desktop_status: Option<DesktopStatus> = match desktop_status_raw {
        Some(raw) if !raw.trim().is_empty() => {
            let mut ds: DesktopStatus = serde_json::from_str(&raw)?;
            if node_offline {
                ds.computer_use_ready = false;
                ds.detail = Some("node offline (stale heartbeat)".to_owned());
            }
            Some(ds)
        }
        _ => None,
    };

    let updated_raw: String = row.try_get("updated_at")?;
    let updated_at = parse_timestamp(&updated_raw)?;

    Ok(InstanceSummary {
        id: InstanceId::new(id_raw),
        node_id,
        name: row.try_get("name")?,
        image: row.try_get("image")?,
        state,
        status_text,
        health,
        url: row.try_get("url")?,
        ports,
        managed: managed_i64 != 0,
        profile,
        version,
        version_drift,
        image_digest,
        image_created_at,
        desktop_status,
        desired_state,
        revision: u32::try_from(revision_i64).unwrap_or(0),
        last_job_id,
        updated_at,
    })
}

fn resolve_instance_profile(profile_col: Option<&str>, spec_raw: Option<&str>) -> InstanceProfile {
    if let Some(parsed) = profile_col
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|raw| InstanceProfile::from_str(raw).ok())
    {
        return parsed;
    }
    if let Some(spec) = spec_raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|raw| serde_json::from_str::<InstanceSpec>(raw).ok())
    {
        return spec.profile;
    }
    InstanceProfile::Headless
}

fn extract_result_string(result: Option<&serde_json::Value>, key: &str) -> Option<String> {
    result
        .and_then(serde_json::Value::as_object)
        .and_then(|obj| obj.get(key))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn generate_webapp_password() -> String {
    use base64::Engine as _;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;

    // Extract 24 uniform CSPRNG bytes (192 bits of entropy) from two v4 UUIDs,
    // skipping the fixed version (index 6) and variant (index 8) bytes of each UUID.
    let mut raw = [0u8; 24];
    let mut out_idx = 0usize;
    for _ in 0..2 {
        let bytes = Uuid::new_v4().into_bytes();
        for (idx, &b) in bytes.iter().enumerate() {
            if idx == 6 || idx == 8 {
                continue;
            }
            if out_idx < raw.len() {
                raw[out_idx] = b;
                out_idx += 1;
            }
        }
    }
    URL_SAFE_NO_PAD.encode(raw)
}

fn redact_create_job_payload(payload_raw: &str) -> Option<String> {
    let mut payload = serde_json::from_str::<CreateInstanceJobPayload>(payload_raw).ok()?;
    payload.webapp.take()?;
    serde_json::to_string(&payload).ok()
}

fn decode_job_summary(row: &SqliteRow) -> Result<JobSummary, StoreError> {
    let id: String = row.try_get("id")?;
    let kind_raw: String = row.try_get("kind")?;
    let kind = JobKind::from_str(&kind_raw).map_err(|err| StoreError::CorruptedRecord {
        message: err.to_string(),
    })?;
    let node_id_raw: String = row.try_get("node_id")?;
    let node_id = parse_uuid(&node_id_raw, "jobs.node_id")?;
    let instance_id: Option<String> = row.try_get("instance_id")?;
    let status_raw: String = row.try_get("status")?;
    let status = JobStatus::from_str(&status_raw).map_err(|err| StoreError::CorruptedRecord {
        message: err.to_string(),
    })?;
    let idempotency_key: String = row.try_get("idempotency_key")?;
    let attempts_i64: i64 = row.try_get("attempts")?;
    let error: Option<String> = row.try_get("error")?;
    let result_raw: Option<String> = row.try_get("result_json")?;
    let result = match result_raw {
        Some(raw) if !raw.trim().is_empty() => Some(serde_json::from_str(&raw)?),
        _ => None,
    };
    let created_raw: String = row.try_get("created_at")?;
    let created_at = parse_timestamp(&created_raw)?;
    let started_raw: Option<String> = row.try_get("started_at")?;
    let started_at = match started_raw {
        Some(raw) if !raw.trim().is_empty() => Some(parse_timestamp(&raw)?),
        _ => None,
    };
    let finished_raw: Option<String> = row.try_get("finished_at")?;
    let finished_at = match finished_raw {
        Some(raw) if !raw.trim().is_empty() => Some(parse_timestamp(&raw)?),
        _ => None,
    };

    Ok(JobSummary {
        id,
        kind,
        node_id,
        instance_id: instance_id.map(InstanceId::new),
        status,
        idempotency_key,
        attempts: u32::try_from(attempts_i64).unwrap_or(0),
        error,
        result,
        created_at,
        started_at,
        finished_at,
    })
}

fn resolve_instance_spec_hints(
    spec_raw: Option<&str>,
    ports_raw: &str,
) -> Result<(Option<u16>, Option<String>), StoreError> {
    if let Some(raw) = spec_raw.map(str::trim).filter(|s| !s.is_empty()) {
        let spec: InstanceSpec = serde_json::from_str(raw)?;
        return Ok((Some(spec.host_port), spec.data_dir));
    }

    if !ports_raw.trim().is_empty() {
        let ports: Vec<PortMapping> = serde_json::from_str(ports_raw)?;
        if let Some(port) = ports
            .iter()
            .find(|p| p.container_port == HERMES_GATEWAY_PORT)
            .and_then(|p| p.host_port)
        {
            return Ok((Some(port), None));
        }
    }

    Ok((None, None))
}

fn parse_uuid(raw: &str, field: &str) -> Result<Uuid, StoreError> {
    Uuid::parse_str(raw).map_err(|err| StoreError::CorruptedRecord {
        message: format!("invalid uuid in {field} '{raw}': {err}"),
    })
}

fn format_timestamp(ts: DateTime<Utc>) -> String {
    ts.to_rfc3339_opts(SecondsFormat::Micros, true)
}

fn parse_timestamp(raw: &str) -> Result<DateTime<Utc>, StoreError> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|err| StoreError::CorruptedRecord {
            message: format!("invalid RFC3339 timestamp '{raw}': {err}"),
        })
}

fn expected_version_from_spec(spec_raw: &str) -> Option<String> {
    let spec: serde_json::Value = serde_json::from_str(spec_raw).ok()?;
    let image = spec.get("image")?.as_str()?;
    let tag = image.rsplit('/').next()?.split(':').nth(1)?;
    let start = tag.find(|c: char| c.is_ascii_digit())?;
    let digits: String = tag[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let trimmed = digits.trim_matches('.');
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}
