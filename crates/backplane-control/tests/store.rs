//! Integration tests for SQLite heartbeat upserts, stale-node degradation, and name conflicts.

use std::collections::BTreeMap;

use backplane_control::db::{DEFAULT_STALE_AFTER_SECS, Store};
use backplane_control::error::StoreError;
use backplane_domain::{
    AgentHeartbeat, HealthStatus, InstanceId, InstanceState, NodeFacts, NodeStatus, OsFamily,
    PlatformCapabilities, PortMapping, ReportedInstance, RuntimeKind, SupportTier,
};
use chrono::{Duration, Utc};
use tempfile::TempDir;
use uuid::Uuid;

fn sample_platform() -> PlatformCapabilities {
    PlatformCapabilities {
        os: OsFamily::Linux,
        arch: "x86_64".to_owned(),
        tier: SupportTier::Tier1,
        runtime_kinds: vec![RuntimeKind::PodmanRootless],
        runtime_kind: Some(RuntimeKind::PodmanRootless),
        runtime_version: Some("4.9.3".to_owned()),
        service_manager: "systemd-user".to_owned(),
        ingress_kind: "cloudflared".to_owned(),
        supports_bot_screen: true,
        capabilities: vec!["rootless_podman".to_owned()],
        limitations: Vec::new(),
    }
}

fn sample_heartbeat(
    node_id: Uuid,
    node_name: &str,
    instances: Vec<ReportedInstance>,
) -> AgentHeartbeat {
    AgentHeartbeat {
        node_id,
        sent_at: Utc::now(),
        node: NodeFacts {
            name: node_name.to_owned(),
            cpu_count: 8,
            memory_total_bytes: 16 * 1024 * 1024 * 1024,
            disk_available_bytes: Some(100 * 1024 * 1024 * 1024),
            podman_version: Some("4.9.3".to_owned()),
            agent_version: "0.1.0".to_owned(),
            labels: BTreeMap::new(),
        },
        platform: sample_platform(),
        instances,
    }
}

async fn temp_store() -> (TempDir, Store) {
    let dir = tempfile::tempdir().expect("create temp dir for sqlite store test");
    let db_path = dir.path().join("backplane-test.db");
    let url = format!("sqlite://{}", db_path.display());
    let store = Store::connect(&url).await.expect("connect temp sqlite db");
    (dir, store)
}

#[tokio::test]
async fn upsert_heartbeat_is_idempotent_and_replaces_removed_instances() {
    let (_dir, store) = temp_store().await;
    let node_id = Uuid::new_v4();
    let t0 = Utc::now();

    let hb1 = sample_heartbeat(
        node_id,
        "node-a",
        vec![
            ReportedInstance {
                name: "hermes-alpha".to_owned(),
                image: "ghcr.io/hermes/hermes-desktop:1.0".to_owned(),
                state: InstanceState::Running,
                status_text: Some("Up 2m".to_owned()),
                health: HealthStatus::Healthy,
                ports: vec![PortMapping {
                    container_port: 9120,
                    host_port: Some(19120),
                    host_ip: Some("127.0.0.1".to_owned()),
                    protocol: "tcp".to_owned(),
                }],
                url: Some("https://alpha.example.com".to_owned()),
            },
            ReportedInstance {
                name: "hermes-beta".to_owned(),
                image: "ghcr.io/hermes/hermes-desktop:1.0".to_owned(),
                state: InstanceState::Stopped,
                status_text: Some("Exited (0)".to_owned()),
                health: HealthStatus::Unknown,
                ports: Vec::new(),
                url: None,
            },
        ],
    );

    store
        .upsert_heartbeat(&hb1, t0)
        .await
        .expect("first heartbeat upsert");
    store
        .upsert_heartbeat(&hb1, t0 + Duration::seconds(5))
        .await
        .expect("idempotent second heartbeat upsert");

    let snap1 = store
        .fleet_snapshot(
            t0 + Duration::seconds(6),
            Duration::seconds(DEFAULT_STALE_AFTER_SECS),
        )
        .await
        .expect("fleet snapshot 1");
    assert_eq!(snap1.nodes.len(), 1);
    assert_eq!(snap1.instances.len(), 2);
    assert_eq!(
        snap1.instances[0].id,
        InstanceId::deterministic(node_id, "hermes-alpha")
    );
    assert_eq!(snap1.instances[0].ports.len(), 1);
    assert_eq!(
        snap1.nodes[0].platform.as_ref().map(|p| p.tier),
        Some(SupportTier::Tier1)
    );

    // Second heartbeat drops hermes-beta and updates hermes-alpha.
    let hb2 = sample_heartbeat(
        node_id,
        "node-a",
        vec![ReportedInstance {
            name: "hermes-alpha".to_owned(),
            image: "ghcr.io/hermes/hermes-desktop:2.0".to_owned(),
            state: InstanceState::Running,
            status_text: Some("Up 10m".to_owned()),
            health: HealthStatus::Healthy,
            ports: Vec::new(),
            url: None,
        }],
    );

    store
        .upsert_heartbeat(&hb2, t0 + Duration::seconds(10))
        .await
        .expect("heartbeat replacing orphan instance");

    let snap2 = store
        .fleet_snapshot(
            t0 + Duration::seconds(11),
            Duration::seconds(DEFAULT_STALE_AFTER_SECS),
        )
        .await
        .expect("fleet snapshot 2");
    assert_eq!(snap2.instances.len(), 1);
    assert_eq!(snap2.instances[0].name, "hermes-alpha");
    assert_eq!(
        snap2.instances[0].image,
        "ghcr.io/hermes/hermes-desktop:2.0"
    );
}

#[tokio::test]
async fn marks_stale_nodes_offline_and_degrades_stale_instances() {
    let (_dir, store) = temp_store().await;
    let node_id = Uuid::new_v4();
    let t0 = Utc::now();

    let hb = sample_heartbeat(
        node_id,
        "node-stale",
        vec![ReportedInstance {
            name: "hermes-live".to_owned(),
            image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
            state: InstanceState::Running,
            status_text: Some("Up 1h".to_owned()),
            health: HealthStatus::Healthy,
            ports: Vec::new(),
            url: None,
        }],
    );

    store.upsert_heartbeat(&hb, t0).await.expect("upsert");

    // At +29s node is still online.
    let fresh = store
        .fleet_snapshot(
            t0 + Duration::seconds(29),
            Duration::seconds(DEFAULT_STALE_AFTER_SECS),
        )
        .await
        .expect("fresh snapshot");
    assert_eq!(fresh.nodes[0].status, NodeStatus::Online);
    assert_eq!(fresh.instances[0].state, InstanceState::Running);
    assert_eq!(fresh.instances[0].health, HealthStatus::Healthy);

    // At +31s node is offline and instance is no longer falsely running/healthy.
    let stale = store
        .fleet_snapshot(
            t0 + Duration::seconds(31),
            Duration::seconds(DEFAULT_STALE_AFTER_SECS),
        )
        .await
        .expect("stale snapshot");
    assert_eq!(stale.nodes[0].status, NodeStatus::Offline);
    assert_eq!(stale.summary.offline_nodes, 1);
    assert_eq!(stale.summary.online_nodes, 0);
    assert_eq!(stale.instances[0].state, InstanceState::Degraded);
    assert_eq!(stale.instances[0].health, HealthStatus::Unknown);
}

#[tokio::test]
async fn rejects_duplicate_node_name_for_different_node_id() {
    let (_dir, store) = temp_store().await;
    let t0 = Utc::now();

    let hb1 = sample_heartbeat(Uuid::new_v4(), "shared-name", Vec::new());
    let hb2 = sample_heartbeat(Uuid::new_v4(), "shared-name", Vec::new());

    store.upsert_heartbeat(&hb1, t0).await.expect("first node");
    let err = store
        .upsert_heartbeat(&hb2, t0 + Duration::seconds(1))
        .await
        .expect_err("second node with same name must fail");
    assert!(matches!(err, StoreError::NodeNameConflict { .. }));
}
