//! SQLite persistence layer with embedded migrations and deterministic fleet snapshot queries.

use std::collections::{BTreeMap, HashSet};
use std::str::FromStr;
use std::time::Duration;

use backplane_domain::{
    AgentHeartbeat, FleetSnapshot, FleetSummary, HealthStatus, InstanceId, InstanceState,
    InstanceSummary, NodeId, NodeStatus, NodeSummary, PlatformCapabilities, PortMapping,
    ReportedInstance,
};
use chrono::{DateTime, SecondsFormat, Utc};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use crate::error::StoreError;

/// Default node heartbeat freshness threshold in seconds (30s).
pub const DEFAULT_STALE_AFTER_SECS: i64 = 30;

/// SQLite-backed store for Phase 1 nodes and instances.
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
    /// Any previously stored instance on this node absent from the heartbeat is removed.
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
                disk_available_bytes, podman_version, agent_version, platform_json, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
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
        .bind(&now_str)
        .execute(&mut *tx)
        .await?;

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
            reported_ids.insert(instance_id.0.clone());

            sqlx::query(
                r#"
                INSERT INTO instances (
                    id, node_id, name, image, state, health, url, status_text, ports_json, updated_at
                )
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                ON CONFLICT(node_id, name) DO UPDATE SET
                    id = excluded.id,
                    image = excluded.image,
                    state = excluded.state,
                    health = excluded.health,
                    url = excluded.url,
                    status_text = excluded.status_text,
                    ports_json = excluded.ports_json,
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
            .bind(&now_str)
            .execute(&mut *tx)
            .await?;
        }

        let existing_ids: Vec<String> =
            sqlx::query_scalar("SELECT id FROM instances WHERE node_id = ?1")
                .bind(&node_id_str)
                .fetch_all(&mut *tx)
                .await?;

        for existing_id in existing_ids {
            if !reported_ids.contains(&existing_id) {
                sqlx::query("DELETE FROM instances WHERE id = ?1")
                    .bind(&existing_id)
                    .execute(&mut *tx)
                    .await?;
            }
        }

        tx.commit().await?;
        Ok(())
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
                disk_available_bytes, podman_version, agent_version, platform_json
            FROM nodes
            ORDER BY name ASC, id ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        let mut nodes = Vec::with_capacity(node_rows.len());
        let mut offline_node_ids = HashSet::new();

        for row in node_rows {
            let id_raw: String = row.try_get("id")?;
            let id = Uuid::parse_str(&id_raw).map_err(|err| StoreError::CorruptedRecord {
                message: format!("invalid node uuid '{id_raw}': {err}"),
            })?;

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
            });
        }

        let instance_rows = sqlx::query(
            r#"
            SELECT
                id, node_id, name, image, state, health, url, status_text, ports_json, updated_at
            FROM instances
            ORDER BY node_id ASC, name ASC, id ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        let mut instances = Vec::with_capacity(instance_rows.len());
        for row in instance_rows {
            let id_raw: String = row.try_get("id")?;
            let node_id_raw: String = row.try_get("node_id")?;
            let node_id: NodeId =
                Uuid::parse_str(&node_id_raw).map_err(|err| StoreError::CorruptedRecord {
                    message: format!("invalid instance node_id '{node_id_raw}': {err}"),
                })?;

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

            if offline_node_ids.contains(&node_id) {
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

            let updated_raw: String = row.try_get("updated_at")?;
            let updated_at = parse_timestamp(&updated_raw)?;

            instances.push(InstanceSummary {
                id: InstanceId::new(id_raw),
                node_id,
                name: row.try_get("name")?,
                image: row.try_get("image")?,
                state,
                status_text,
                health,
                url: row.try_get("url")?,
                ports,
                updated_at,
            });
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
