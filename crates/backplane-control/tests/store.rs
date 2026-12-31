//! Integration tests for SQLite heartbeat upserts, stale-node degradation, lifecycle jobs, and managed reconciliation.

use std::collections::BTreeMap;

use backplane_control::db::{DEFAULT_STALE_AFTER_SECS, Store};
use backplane_control::error::StoreError;
use backplane_domain::{
    AgentHeartbeat, CreateInstanceJobPayload, CreateInstanceRequest, DesktopStatus, HealthStatus,
    InstanceAction, InstanceActionJobPayload, InstanceId, InstanceProfile, InstanceState, JobKind,
    JobResultRequest, JobResultStatus, JobStatus, NodeDisk, NodeFacts, NodeGpu, NodeGpuMetric,
    NodeHardware, NodeMetricSample, NodeStatus, OsFamily, PlatformCapabilities, PortMapping,
    RemoveInstanceRequest, RemoveMode, ReportedInstance, RuntimeKind, SupportTier,
    UpdateInstanceJobPayload, UpdateInstanceRequest, UpdateInstanceResourcesRequest,
    UpdateResourcesJobPayload,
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
            hardware: NodeHardware::default(),
        },
        platform: sample_platform(),
        instances,
        metrics: None,
    }
}

fn sample_create_request(node_id: Uuid, name: &str, port: u16) -> CreateInstanceRequest {
    CreateInstanceRequest {
        name: name.to_owned(),
        node_id,
        image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
        host_port: port,
        profile: InstanceProfile::Headless,
        public_url: None,
        webapp_username: None,
        provision_webapp: true,
        data_dir: None,
        memory_bytes: Some(2 * 1024 * 1024 * 1024),
        cpus: Some(1.0),
        shm_bytes: Some(64 * 1024 * 1024),
        pids_limit: Some(256),
        disk_bytes: None,
        env: BTreeMap::from([("HERMES_MODE".to_owned(), "desktop".to_owned())]),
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
                version: None,
                image_digest: None,
                image_created_at: None,
                profile: None,
                desktop_status: None,
            },
            ReportedInstance {
                name: "hermes-beta".to_owned(),
                image: "ghcr.io/hermes/hermes-desktop:1.0".to_owned(),
                state: InstanceState::Stopped,
                status_text: Some("Exited (0)".to_owned()),
                health: HealthStatus::Unknown,
                ports: Vec::new(),
                url: None,
                version: None,
                image_digest: None,
                image_created_at: None,
                profile: None,
                desktop_status: None,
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
    assert!(!snap1.instances[0].managed);
    assert_eq!(snap1.instances[0].revision, 0);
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
            version: None,
            image_digest: None,
            image_created_at: None,
            profile: None,
            desktop_status: None,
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
            version: None,
            image_digest: None,
            image_created_at: None,
            profile: None,
            desktop_status: None,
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

#[tokio::test]
async fn create_instance_validation_idempotency_and_duplicate_rejection() {
    let (_dir, store) = temp_store().await;
    let node_id = Uuid::new_v4();
    let t0 = Utc::now();

    // Missing node must fail.
    let missing_node = store
        .enqueue_create_instance(
            sample_create_request(node_id, "hermes-new", 19120),
            "key-missing-node",
            t0,
        )
        .await;
    assert!(matches!(missing_node, Err(StoreError::NodeNotFound { .. })));

    // Register node with an unmanaged discovered container.
    let hb = sample_heartbeat(
        node_id,
        "node-lifecycle",
        vec![ReportedInstance {
            name: "hermes-dai".to_owned(),
            image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
            state: InstanceState::Running,
            status_text: Some("Up 1h".to_owned()),
            health: HealthStatus::Healthy,
            ports: Vec::new(),
            url: None,
            version: None,
            image_digest: None,
            image_created_at: None,
            profile: None,
            desktop_status: None,
        }],
    );
    store.upsert_heartbeat(&hb, t0).await.expect("upsert node");

    // Bad name and low port rejected.
    assert!(matches!(
        store
            .enqueue_create_instance(
                sample_create_request(node_id, "Bad_Name", 19120),
                "k-bad-name",
                t0,
            )
            .await,
        Err(StoreError::InvalidSpec(_))
    ));
    assert!(matches!(
        store
            .enqueue_create_instance(
                sample_create_request(node_id, "hermes-low-port", 80),
                "k-low-port",
                t0,
            )
            .await,
        Err(StoreError::InvalidSpec(_))
    ));

    // Colliding with existing unmanaged container name rejected.
    assert!(matches!(
        store
            .enqueue_create_instance(
                sample_create_request(node_id, "hermes-dai", 19121),
                "k-dup-unmanaged",
                t0,
            )
            .await,
        Err(StoreError::InstanceAlreadyExists { .. })
    ));

    // Valid create enqueues job and sets managed metadata.
    let created = store
        .enqueue_create_instance(
            sample_create_request(node_id, "hermes-pilot", 19122),
            "create-key-1",
            t0,
        )
        .await
        .expect("enqueue create");
    assert!(created.instance.managed);
    assert_eq!(created.instance.revision, 1);
    assert_eq!(created.instance.desired_state.as_deref(), Some("running"));
    assert_eq!(
        created.instance.last_job_id.as_deref(),
        Some(created.job.id.as_str())
    );
    assert_eq!(created.job.kind, JobKind::CreateInstance);
    assert_eq!(created.job.status, JobStatus::Pending);

    // Replaying same idempotency key returns identical job without duplicate.
    let replayed = store
        .enqueue_create_instance(
            sample_create_request(node_id, "hermes-pilot", 19122),
            "create-key-1",
            t0 + Duration::seconds(1),
        )
        .await
        .expect("idempotent replay");
    assert_eq!(replayed.job.id, created.job.id);
    assert_eq!(replayed.instance.id, created.instance.id);

    // Different idempotency key with same name rejected as duplicate.
    let dup = store
        .enqueue_create_instance(
            sample_create_request(node_id, "hermes-pilot", 19123),
            "create-key-2",
            t0 + Duration::seconds(2),
        )
        .await;
    assert!(matches!(dup, Err(StoreError::InstanceAlreadyExists { .. })));
}

#[tokio::test]
async fn claim_complete_actions_and_heartbeat_reconciliation_for_managed_instances() {
    let (_dir, store) = temp_store().await;
    let node_id = Uuid::new_v4();
    let other_node = Uuid::new_v4();
    let t0 = Utc::now();

    let unmanaged = ReportedInstance {
        name: "hermes-legacy".to_owned(),
        image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
        state: InstanceState::Running,
        status_text: Some("Up 1h".to_owned()),
        health: HealthStatus::Healthy,
        ports: Vec::new(),
        url: None,
        version: None,
        image_digest: None,
        image_created_at: None,
        profile: None,
        desktop_status: None,
    };
    store
        .upsert_heartbeat(
            &sample_heartbeat(node_id, "node-1", vec![unmanaged.clone()]),
            t0,
        )
        .await
        .expect("seed node");

    // Actions on unmanaged container must fail.
    let unmanaged_id = InstanceId::deterministic(node_id, "hermes-legacy");
    let unmanaged_err = store
        .enqueue_instance_action(unmanaged_id.as_str(), InstanceAction::Stop, "act-unm", t0)
        .await;
    assert!(matches!(
        unmanaged_err,
        Err(StoreError::InstanceUnmanaged { .. })
    ));

    // Enqueue two creates to test FIFO claim order.
    let c1 = store
        .enqueue_create_instance(
            sample_create_request(node_id, "hermes-first", 19130),
            "k-c1",
            t0 + Duration::seconds(1),
        )
        .await
        .expect("create first");
    let c2 = store
        .enqueue_create_instance(
            sample_create_request(node_id, "hermes-second", 19131),
            "k-c2",
            t0 + Duration::seconds(2),
        )
        .await
        .expect("create second");

    // Heartbeat without managed containers yet must preserve pending managed rows.
    store
        .upsert_heartbeat(
            &sample_heartbeat(node_id, "node-1", vec![unmanaged.clone()]),
            t0 + Duration::seconds(3),
        )
        .await
        .expect("heartbeat while pending");

    let snap_pending = store
        .fleet_snapshot(
            t0 + Duration::seconds(3),
            Duration::seconds(DEFAULT_STALE_AFTER_SECS),
        )
        .await
        .expect("snapshot pending");
    assert_eq!(snap_pending.instances.len(), 3);

    // Claim oldest pending job first.
    let claimed1 = store
        .claim_next_job_for_node(node_id, t0 + Duration::seconds(4))
        .await
        .expect("claim 1")
        .expect("job 1 claimed");
    assert_eq!(claimed1.id, c1.job.id);
    assert_eq!(claimed1.kind, JobKind::CreateInstance);

    let job1_running = store
        .get_job(&claimed1.id)
        .await
        .expect("get job 1")
        .expect("job 1 exists");
    assert_eq!(job1_running.status, JobStatus::Running);
    assert_eq!(job1_running.attempts, 1);
    assert!(job1_running.started_at.is_some());

    // Wrong node cannot complete job.
    let wrong_node_err = store
        .complete_job(
            &claimed1.id,
            &JobResultRequest {
                node_id: other_node,
                status: JobResultStatus::Succeeded,
                result: None,
                error: None,
            },
            t0 + Duration::seconds(5),
        )
        .await;
    assert!(matches!(
        wrong_node_err,
        Err(StoreError::JobNodeMismatch { .. })
    ));

    // Complete job 1 succeeded.
    let done1 = store
        .complete_job(
            &claimed1.id,
            &JobResultRequest {
                node_id,
                status: JobResultStatus::Succeeded,
                result: Some(serde_json::json!({"container_id": "cid-first"})),
                error: None,
            },
            t0 + Duration::seconds(5),
        )
        .await
        .expect("complete job 1");
    assert_eq!(done1.status, JobStatus::Succeeded);
    assert!(done1.finished_at.is_some());

    // Completing an already succeeded job is rejected.
    let repeat_err = store
        .complete_job(
            &claimed1.id,
            &JobResultRequest {
                node_id,
                status: JobResultStatus::Succeeded,
                result: None,
                error: None,
            },
            t0 + Duration::seconds(6),
        )
        .await;
    assert!(matches!(repeat_err, Err(StoreError::JobNotRunning { .. })));

    // Claim and fail job 2.
    let claimed2 = store
        .claim_next_job_for_node(node_id, t0 + Duration::seconds(6))
        .await
        .expect("claim 2")
        .expect("job 2 claimed");
    assert_eq!(claimed2.id, c2.job.id);
    assert!(
        store
            .claim_next_job_for_node(node_id, t0 + Duration::seconds(6))
            .await
            .expect("claim empty")
            .is_none()
    );

    let done2 = store
        .complete_job(
            &claimed2.id,
            &JobResultRequest {
                node_id,
                status: JobResultStatus::Failed,
                result: None,
                error: Some("image pull failed".to_owned()),
            },
            t0 + Duration::seconds(7),
        )
        .await
        .expect("fail job 2");
    assert_eq!(done2.status, JobStatus::Failed);
    assert_eq!(done2.error.as_deref(), Some("image pull failed"));

    // Heartbeat reporting hermes-first preserves managed metadata while updating actual health.
    store
        .upsert_heartbeat(
            &sample_heartbeat(
                node_id,
                "node-1",
                vec![
                    unmanaged.clone(),
                    ReportedInstance {
                        name: "hermes-first".to_owned(),
                        image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
                        state: InstanceState::Running,
                        status_text: Some("Up 10s (healthy)".to_owned()),
                        health: HealthStatus::Healthy,
                        ports: Vec::new(),
                        url: None,
                        version: None,
                        image_digest: None,
                        image_created_at: None,
                        profile: None,
                        desktop_status: None,
                    },
                ],
            ),
            t0 + Duration::seconds(8),
        )
        .await
        .expect("heartbeat with managed container");

    let snap_after_hb = store
        .fleet_snapshot(
            t0 + Duration::seconds(8),
            Duration::seconds(DEFAULT_STALE_AFTER_SECS),
        )
        .await
        .expect("snapshot after hb");
    let first = snap_after_hb
        .instances
        .iter()
        .find(|i| i.name == "hermes-first")
        .expect("hermes-first present");
    assert!(first.managed);
    assert_eq!(first.revision, 1);
    assert_eq!(first.desired_state.as_deref(), Some("running"));
    assert_eq!(first.health, HealthStatus::Healthy);

    // Heartbeat omitting hermes-first marks it degraded without wiping managed metadata.
    store
        .upsert_heartbeat(
            &sample_heartbeat(node_id, "node-1", vec![unmanaged.clone()]),
            t0 + Duration::seconds(9),
        )
        .await
        .expect("heartbeat missing managed container");
    let snap_missing = store
        .fleet_snapshot(
            t0 + Duration::seconds(9),
            Duration::seconds(DEFAULT_STALE_AFTER_SECS),
        )
        .await
        .expect("snapshot missing managed");
    let missing_first = snap_missing
        .instances
        .iter()
        .find(|i| i.name == "hermes-first")
        .expect("managed row preserved");
    assert!(missing_first.managed);
    assert_eq!(missing_first.state, InstanceState::Degraded);
    assert_eq!(missing_first.health, HealthStatus::Unknown);

    // Action concurrency & idempotency + delete hiding from fleet.
    let stop_job = store
        .enqueue_instance_action(
            c1.instance.id.as_str(),
            InstanceAction::Stop,
            "stop-key-1",
            t0 + Duration::seconds(10),
        )
        .await
        .expect("enqueue stop");
    let stop_replay = store
        .enqueue_instance_action(
            c1.instance.id.as_str(),
            InstanceAction::Stop,
            "stop-key-1",
            t0 + Duration::seconds(10),
        )
        .await
        .expect("replay stop");
    assert_eq!(stop_replay.id, stop_job.id);

    let concurrent = store
        .enqueue_instance_action(
            c1.instance.id.as_str(),
            InstanceAction::Restart,
            "restart-key-concurrent",
            t0 + Duration::seconds(10),
        )
        .await;
    assert!(matches!(
        concurrent,
        Err(StoreError::JobAlreadyInProgress { .. })
    ));

    let claimed_stop = store
        .claim_next_job_for_node(node_id, t0 + Duration::seconds(11))
        .await
        .expect("claim stop")
        .expect("stop job");
    store
        .complete_job(
            &claimed_stop.id,
            &JobResultRequest {
                node_id,
                status: JobResultStatus::Succeeded,
                result: None,
                error: None,
            },
            t0 + Duration::seconds(12),
        )
        .await
        .expect("complete stop");

    let del_job = store
        .enqueue_instance_action(
            c1.instance.id.as_str(),
            InstanceAction::Delete,
            "del-key-1",
            t0 + Duration::seconds(13),
        )
        .await
        .expect("enqueue delete");
    let claimed_del = store
        .claim_next_job_for_node(node_id, t0 + Duration::seconds(14))
        .await
        .expect("claim delete")
        .expect("delete job");
    assert_eq!(claimed_del.id, del_job.id);
    store
        .complete_job(
            &claimed_del.id,
            &JobResultRequest {
                node_id,
                status: JobResultStatus::Succeeded,
                result: None,
                error: None,
            },
            t0 + Duration::seconds(15),
        )
        .await
        .expect("complete delete");

    let snap_deleted = store
        .fleet_snapshot(
            t0 + Duration::seconds(15),
            Duration::seconds(DEFAULT_STALE_AFTER_SECS),
        )
        .await
        .expect("snapshot after delete");
    assert!(
        snap_deleted
            .instances
            .iter()
            .all(|i| i.name != "hermes-first"),
        "deleted managed instance must be hidden from fleet"
    );

    // Actions on deleted instance return InstanceNotFound.
    let post_del_action = store
        .enqueue_instance_action(
            c1.instance.id.as_str(),
            InstanceAction::Start,
            "start-after-del",
            t0 + Duration::seconds(16),
        )
        .await;
    assert!(matches!(
        post_del_action,
        Err(StoreError::InstanceNotFound { .. })
    ));

    // Re-creating the same name after deletion succeeds cleanly.
    let recreated = store
        .enqueue_create_instance(
            sample_create_request(node_id, "hermes-first", 19135),
            "k-recreate",
            t0 + Duration::seconds(17),
        )
        .await
        .expect("recreate deleted name");
    assert_eq!(recreated.instance.revision, 1);
    assert!(recreated.instance.managed);
}

#[tokio::test]
async fn action_job_payload_includes_host_port_from_stored_spec() {
    let (_dir, store) = temp_store().await;
    let node_id = Uuid::new_v4();
    let t0 = Utc::now();

    store
        .upsert_heartbeat(&sample_heartbeat(node_id, "node-ports", Vec::new()), t0)
        .await
        .expect("seed node");

    let created = store
        .enqueue_create_instance(
            sample_create_request(node_id, "hermes-probed", 19222),
            "k-create-probed",
            t0 + Duration::seconds(1),
        )
        .await
        .expect("enqueue create");

    let claimed_create = store
        .claim_next_job_for_node(node_id, t0 + Duration::seconds(2))
        .await
        .expect("claim create")
        .expect("create job");
    store
        .complete_job(
            &claimed_create.id,
            &JobResultRequest {
                node_id,
                status: JobResultStatus::Succeeded,
                result: None,
                error: None,
            },
            t0 + Duration::seconds(3),
        )
        .await
        .expect("complete create");

    for (idx, action) in [InstanceAction::Start, InstanceAction::Restart]
        .into_iter()
        .enumerate()
    {
        let offset = i64::try_from(idx).unwrap_or(0) * 3;
        let _ = store
            .enqueue_instance_action(
                created.instance.id.as_str(),
                action,
                &format!("k-action-{}", action.as_str()),
                t0 + Duration::seconds(4 + offset),
            )
            .await
            .expect("enqueue action");
        let claimed = store
            .claim_next_job_for_node(node_id, t0 + Duration::seconds(5 + offset))
            .await
            .expect("claim action")
            .expect("action job");
        let payload: InstanceActionJobPayload =
            serde_json::from_str(&claimed.payload_json).expect("decode action payload");
        assert_eq!(payload.instance_id, created.instance.id);
        assert_eq!(payload.name, "hermes-probed");
        assert_eq!(payload.host_port, Some(19222));

        store
            .complete_job(
                &claimed.id,
                &JobResultRequest {
                    node_id,
                    status: JobResultStatus::Succeeded,
                    result: None,
                    error: None,
                },
                t0 + Duration::seconds(6 + offset),
            )
            .await
            .expect("complete action");
    }
}

#[tokio::test]
async fn remove_modes_enqueue_idempotency_and_completion_semantics() {
    let (_dir, store) = temp_store().await;
    let node_id = Uuid::new_v4();
    let t0 = Utc::now();

    let unmanaged = ReportedInstance {
        name: "hermes-unmanaged".to_owned(),
        image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
        state: InstanceState::Running,
        status_text: Some("Up 1h".to_owned()),
        health: HealthStatus::Healthy,
        ports: Vec::new(),
        url: None,
        version: None,
        image_digest: None,
        image_created_at: None,
        profile: None,
        desktop_status: None,
    };
    store
        .upsert_heartbeat(&sample_heartbeat(node_id, "node-rem", vec![unmanaged]), t0)
        .await
        .expect("seed node");

    let unmanaged_id = InstanceId::deterministic(node_id, "hermes-unmanaged");
    for mode in [RemoveMode::Delete, RemoveMode::Archive, RemoveMode::Export] {
        let err = store
            .enqueue_instance_remove(
                unmanaged_id.as_str(),
                RemoveInstanceRequest {
                    mode,
                    delete_data: true,
                },
                &format!("unm-{}", mode.as_str()),
                t0,
            )
            .await;
        assert!(matches!(err, Err(StoreError::InstanceUnmanaged { .. })));
    }

    let mut req = sample_create_request(node_id, "hermes-rem", 19230);
    req.data_dir = Some("custom/hermes-rem".to_owned());
    let created = store
        .enqueue_create_instance(req, "k-create-rem", t0 + Duration::seconds(1))
        .await
        .expect("enqueue create");
    let claimed_create = store
        .claim_next_job_for_node(node_id, t0 + Duration::seconds(2))
        .await
        .expect("claim create")
        .expect("create job");
    store
        .complete_job(
            &claimed_create.id,
            &JobResultRequest {
                node_id,
                status: JobResultStatus::Succeeded,
                result: None,
                error: None,
            },
            t0 + Duration::seconds(3),
        )
        .await
        .expect("complete create");

    // 1. Export normalizes delete_data=false, carries data_dir, and preserves instance Running state.
    let export_job = store
        .enqueue_instance_remove(
            created.instance.id.as_str(),
            RemoveInstanceRequest {
                mode: RemoveMode::Export,
                delete_data: true,
            },
            "k-export-1",
            t0 + Duration::seconds(4),
        )
        .await
        .expect("enqueue export");
    assert_eq!(export_job.kind, JobKind::ExportInstance);

    let claimed_export = store
        .claim_next_job_for_node(node_id, t0 + Duration::seconds(5))
        .await
        .expect("claim export")
        .expect("export job");
    let export_payload: InstanceActionJobPayload =
        serde_json::from_str(&claimed_export.payload_json).expect("decode export payload");
    assert_eq!(
        export_payload.data_dir.as_deref(),
        Some("custom/hermes-rem")
    );
    assert!(!export_payload.delete_data, "export must never delete data");

    store
        .complete_job(
            &claimed_export.id,
            &JobResultRequest {
                node_id,
                status: JobResultStatus::Succeeded,
                result: Some(serde_json::json!({
                    "archive_path": "/tmp/fake.zip",
                    "file_name": "fake.zip",
                    "size_bytes": 22,
                    "sha256": "deadbeef",
                    "mode": "export"
                })),
                error: None,
            },
            t0 + Duration::seconds(6),
        )
        .await
        .expect("complete export");

    let snap_after_export = store
        .fleet_snapshot(
            t0 + Duration::seconds(6),
            Duration::seconds(DEFAULT_STALE_AFTER_SECS),
        )
        .await
        .expect("snapshot after export");
    let inst_after_export = snap_after_export
        .instances
        .iter()
        .find(|i| i.name == "hermes-rem")
        .expect("exported instance must remain in fleet");
    assert_eq!(inst_after_export.state, InstanceState::Running);
    assert_eq!(inst_after_export.desired_state.as_deref(), Some("running"));
    assert_eq!(
        inst_after_export.last_job_id.as_deref(),
        Some(export_job.id.as_str())
    );

    // 2. Archive supports idempotency replay and detects delete_data mismatch conflicts.
    let archive_job = store
        .enqueue_instance_remove(
            created.instance.id.as_str(),
            RemoveInstanceRequest {
                mode: RemoveMode::Archive,
                delete_data: true,
            },
            "k-archive-1",
            t0 + Duration::seconds(7),
        )
        .await
        .expect("enqueue archive");
    assert_eq!(archive_job.kind, JobKind::ArchiveInstance);

    let archive_replay = store
        .enqueue_instance_remove(
            created.instance.id.as_str(),
            RemoveInstanceRequest {
                mode: RemoveMode::Archive,
                delete_data: true,
            },
            "k-archive-1",
            t0 + Duration::seconds(7),
        )
        .await
        .expect("replay archive");
    assert_eq!(archive_replay.id, archive_job.id);

    let archive_mismatch = store
        .enqueue_instance_remove(
            created.instance.id.as_str(),
            RemoveInstanceRequest {
                mode: RemoveMode::Archive,
                delete_data: false,
            },
            "k-archive-1",
            t0 + Duration::seconds(7),
        )
        .await;
    assert!(matches!(
        archive_mismatch,
        Err(StoreError::IdempotencyKeyConflict { .. })
    ));

    let claimed_archive = store
        .claim_next_job_for_node(node_id, t0 + Duration::seconds(8))
        .await
        .expect("claim archive")
        .expect("archive job");
    let archive_payload: InstanceActionJobPayload =
        serde_json::from_str(&claimed_archive.payload_json).expect("decode archive payload");
    assert!(archive_payload.delete_data);
    assert_eq!(
        archive_payload.data_dir.as_deref(),
        Some("custom/hermes-rem")
    );

    store
        .complete_job(
            &claimed_archive.id,
            &JobResultRequest {
                node_id,
                status: JobResultStatus::Succeeded,
                result: Some(serde_json::json!({
                    "archive_path": "/tmp/fake-archive.zip",
                    "file_name": "fake-archive.zip",
                    "size_bytes": 100,
                    "sha256": "cafebabe",
                    "mode": "archive"
                })),
                error: None,
            },
            t0 + Duration::seconds(9),
        )
        .await
        .expect("complete archive");

    // Archived instance becomes deleted tombstone and disappears from fleet.
    let snap_after_archive = store
        .fleet_snapshot(
            t0 + Duration::seconds(9),
            Duration::seconds(DEFAULT_STALE_AFTER_SECS),
        )
        .await
        .expect("snapshot after archive");
    assert!(
        snap_after_archive
            .instances
            .iter()
            .all(|i| i.name != "hermes-rem"),
        "archived instance must be hidden from fleet like deleted"
    );
}

#[tokio::test]
async fn profile_metadata_update_job_and_resource_patch_persistence() {
    let (_dir, store) = temp_store().await;
    let node_id = Uuid::new_v4();
    let t0 = Utc::now();

    // Seed node with an unmanaged container (defaults to headless profile).
    let unmanaged = ReportedInstance {
        name: "hermes-unmanaged".to_owned(),
        image: "ghcr.io/hermes/hermes-desktop:v1".to_owned(),
        state: InstanceState::Running,
        status_text: Some("Up 10m".to_owned()),
        health: HealthStatus::Healthy,
        ports: Vec::new(),
        url: None,
        version: Some("0.8.0".to_owned()),
        image_digest: Some("sha256:aaa111".to_owned()),
        image_created_at: Some("2026-12-01T00:00:00Z".to_owned()),
        profile: None,
        desktop_status: None,
    };
    store
        .upsert_heartbeat(
            &sample_heartbeat(node_id, "node-p3", vec![unmanaged.clone()]),
            t0,
        )
        .await
        .expect("seed node");

    let snap_init = store
        .fleet_snapshot(t0, Duration::seconds(DEFAULT_STALE_AFTER_SECS))
        .await
        .expect("snapshot init");
    assert_eq!(snap_init.instances[0].profile, InstanceProfile::Headless);
    assert_eq!(snap_init.instances[0].version.as_deref(), Some("0.8.0"));
    assert_eq!(
        snap_init.instances[0].image_digest.as_deref(),
        Some("sha256:aaa111")
    );
    assert_eq!(
        snap_init.instances[0].image_created_at.as_deref(),
        Some("2026-12-01T00:00:00Z")
    );

    // Unmanaged instance rejects update and resource patch.
    let unm_id = InstanceId::deterministic(node_id, "hermes-unmanaged");
    assert!(matches!(
        store
            .enqueue_instance_update(
                unm_id.as_str(),
                UpdateInstanceRequest {
                    image: "ghcr.io/hermes/hermes-desktop:v2".to_owned(),
                },
                "upd-unm",
                t0,
            )
            .await,
        Err(StoreError::InstanceUnmanaged { .. })
    ));
    assert!(matches!(
        store
            .update_instance_resources(
                unm_id.as_str(),
                UpdateInstanceResourcesRequest {
                    memory_bytes: Some(1024 * 1024 * 1024),
                    ..Default::default()
                },
                t0,
                Duration::seconds(DEFAULT_STALE_AFTER_SECS),
            )
            .await,
        Err(StoreError::InstanceUnmanaged { .. })
    ));

    // Create desktop profile instance with omitted resource fields -> suggested defaults stored.
    let create_req = CreateInstanceRequest {
        name: "hermes-desk".to_owned(),
        node_id,
        image: "ghcr.io/hermes/hermes-desktop:v1".to_owned(),
        host_port: 19300,
        profile: InstanceProfile::Desktop,
        public_url: None,
        webapp_username: None,
        provision_webapp: true,
        data_dir: None,
        memory_bytes: None,
        cpus: None,
        shm_bytes: None,
        pids_limit: None,
        disk_bytes: Some(50 * 1024 * 1024 * 1024),
        env: BTreeMap::new(),
    };
    let created = store
        .enqueue_create_instance(create_req, "k-create-desk", t0 + Duration::seconds(1))
        .await
        .expect("enqueue desktop create");
    assert_eq!(created.instance.profile, InstanceProfile::Desktop);
    assert_eq!(created.instance.revision, 1);

    let claimed_create = store
        .claim_next_job_for_node(node_id, t0 + Duration::seconds(2))
        .await
        .expect("claim create")
        .expect("create job");
    store
        .complete_job(
            &claimed_create.id,
            &JobResultRequest {
                node_id,
                status: JobResultStatus::Succeeded,
                result: None,
                error: None,
            },
            t0 + Duration::seconds(3),
        )
        .await
        .expect("complete create");

    // Heartbeat reports runtime metadata + desktop status.
    store
        .upsert_heartbeat(
            &sample_heartbeat(
                node_id,
                "node-p3",
                vec![
                    unmanaged,
                    ReportedInstance {
                        name: "hermes-desk".to_owned(),
                        image: "ghcr.io/hermes/hermes-desktop:v1".to_owned(),
                        state: InstanceState::Running,
                        status_text: Some("Up 1m".to_owned()),
                        health: HealthStatus::Healthy,
                        ports: Vec::new(),
                        url: None,
                        version: Some("1.0.0".to_owned()),
                        image_digest: Some("sha256:111111".to_owned()),
                        image_created_at: Some("2026-12-20T00:00:00Z".to_owned()),
                        profile: Some(InstanceProfile::Desktop),
                        desktop_status: Some(DesktopStatus {
                            available: true,
                            computer_use_ready: true,
                            display: Some(":99".to_owned()),
                            detail: Some("desktop runtime active".to_owned()),
                        }),
                    },
                ],
            ),
            t0 + Duration::seconds(4),
        )
        .await
        .expect("heartbeat with desktop metadata");

    let snap_online = store
        .fleet_snapshot(
            t0 + Duration::seconds(5),
            Duration::seconds(DEFAULT_STALE_AFTER_SECS),
        )
        .await
        .expect("online snapshot");
    let desk = snap_online
        .instances
        .iter()
        .find(|i| i.name == "hermes-desk")
        .expect("desk present");
    assert_eq!(desk.profile, InstanceProfile::Desktop);
    assert_eq!(desk.version.as_deref(), Some("1.0.0"));
    assert_eq!(desk.image_digest.as_deref(), Some("sha256:111111"));
    assert!(desk.desktop_status.as_ref().is_some_and(|d| d.available
        && d.computer_use_ready
        && d.display.as_deref() == Some(":99")));

    // PATCH resources increments revision to 2 and persists new limits.
    let patched = store
        .update_instance_resources(
            created.instance.id.as_str(),
            UpdateInstanceResourcesRequest {
                memory_bytes: Some(6 * 1024 * 1024 * 1024),
                cpus: Some(3.0),
                shm_bytes: None,
                pids_limit: Some(1024),
                disk_bytes: None,
            },
            t0 + Duration::seconds(6),
            Duration::seconds(DEFAULT_STALE_AFTER_SECS),
        )
        .await
        .expect("patch resources");
    assert_eq!(patched.instance.revision, 2);
    assert!(patched.applies_on_next_recreate);
    assert_eq!(patched.resources.memory_bytes, Some(6 * 1024 * 1024 * 1024));
    assert_eq!(patched.resources.cpus, Some(3.0));
    assert_eq!(patched.resources.pids_limit, Some(1024));
    assert_eq!(patched.resources.disk_bytes, Some(50 * 1024 * 1024 * 1024));

    // Enqueue update job -> carries patched resources + target_revision 3; failure leaves spec/rev unchanged.
    let failed_upd = store
        .enqueue_instance_update(
            created.instance.id.as_str(),
            UpdateInstanceRequest {
                image: "ghcr.io/hermes/hermes-desktop:v2-bad".to_owned(),
            },
            "k-upd-fail",
            t0 + Duration::seconds(7),
        )
        .await
        .expect("enqueue failed update");
    assert_eq!(failed_upd.kind, JobKind::UpdateInstance);

    // Active update job blocks resource patches.
    assert!(matches!(
        store
            .update_instance_resources(
                created.instance.id.as_str(),
                UpdateInstanceResourcesRequest {
                    pids_limit: Some(2048),
                    ..Default::default()
                },
                t0 + Duration::seconds(7),
                Duration::seconds(DEFAULT_STALE_AFTER_SECS),
            )
            .await,
        Err(StoreError::JobAlreadyInProgress { .. })
    ));

    let claimed_fail_upd = store
        .claim_next_job_for_node(node_id, t0 + Duration::seconds(8))
        .await
        .expect("claim fail update")
        .expect("fail update job");
    let fail_payload: UpdateInstanceJobPayload =
        serde_json::from_str(&claimed_fail_upd.payload_json).expect("decode update payload");
    assert_eq!(
        fail_payload.old_spec.image,
        "ghcr.io/hermes/hermes-desktop:v1"
    );
    assert_eq!(
        fail_payload.new_spec.image,
        "ghcr.io/hermes/hermes-desktop:v2-bad"
    );
    assert_eq!(fail_payload.new_spec.pids_limit, Some(1024));
    assert_eq!(fail_payload.target_revision, 3);

    store
        .complete_job(
            &claimed_fail_upd.id,
            &JobResultRequest {
                node_id,
                status: JobResultStatus::Failed,
                result: None,
                error: Some("readiness failed; rolled back".to_owned()),
            },
            t0 + Duration::seconds(9),
        )
        .await
        .expect("complete failed update");

    let snap_after_fail = store
        .fleet_snapshot(
            t0 + Duration::seconds(9),
            Duration::seconds(DEFAULT_STALE_AFTER_SECS),
        )
        .await
        .expect("snapshot after fail");
    let desk_fail = snap_after_fail
        .instances
        .iter()
        .find(|i| i.name == "hermes-desk")
        .expect("desk present");
    assert_eq!(desk_fail.image, "ghcr.io/hermes/hermes-desktop:v1");
    assert_eq!(desk_fail.revision, 2);
    assert_eq!(desk_fail.version.as_deref(), Some("1.0.0"));

    // Enqueue succeeding update job -> updates image, revision 3, and refreshes metadata.
    let ok_upd = store
        .enqueue_instance_update(
            created.instance.id.as_str(),
            UpdateInstanceRequest {
                image: "ghcr.io/hermes/hermes-desktop:v2".to_owned(),
            },
            "k-upd-ok",
            t0 + Duration::seconds(10),
        )
        .await
        .expect("enqueue ok update");
    let ok_upd_replay = store
        .enqueue_instance_update(
            created.instance.id.as_str(),
            UpdateInstanceRequest {
                image: "ghcr.io/hermes/hermes-desktop:v2".to_owned(),
            },
            "k-upd-ok",
            t0 + Duration::seconds(10),
        )
        .await
        .expect("replay ok update");
    assert_eq!(ok_upd_replay.id, ok_upd.id);

    let claimed_ok_upd = store
        .claim_next_job_for_node(node_id, t0 + Duration::seconds(11))
        .await
        .expect("claim ok update")
        .expect("ok update job");
    store
        .complete_job(
            &claimed_ok_upd.id,
            &JobResultRequest {
                node_id,
                status: JobResultStatus::Succeeded,
                result: Some(serde_json::json!({
                    "action": "update",
                    "image": "ghcr.io/hermes/hermes-desktop:v2",
                    "version": "2.0.0",
                    "image_digest": "sha256:222222"
                })),
                error: None,
            },
            t0 + Duration::seconds(12),
        )
        .await
        .expect("complete ok update");

    let snap_after_ok = store
        .fleet_snapshot(
            t0 + Duration::seconds(12),
            Duration::seconds(DEFAULT_STALE_AFTER_SECS),
        )
        .await
        .expect("snapshot after ok");
    let desk_ok = snap_after_ok
        .instances
        .iter()
        .find(|i| i.name == "hermes-desk")
        .expect("desk present");
    assert_eq!(desk_ok.image, "ghcr.io/hermes/hermes-desktop:v2");
    assert_eq!(desk_ok.revision, 3);
    assert_eq!(desk_ok.profile, InstanceProfile::Desktop);
    assert_eq!(desk_ok.version.as_deref(), Some("2.0.0"));
    assert_eq!(desk_ok.image_digest.as_deref(), Some("sha256:222222"));
    assert_eq!(desk_ok.image_created_at, None);

    // When node goes stale, desktop_status.computer_use_ready degrades to false.
    let snap_stale = store
        .fleet_snapshot(
            t0 + Duration::seconds(60),
            Duration::seconds(DEFAULT_STALE_AFTER_SECS),
        )
        .await
        .expect("stale snapshot");
    let desk_stale = snap_stale
        .instances
        .iter()
        .find(|i| i.name == "hermes-desk")
        .expect("desk present");
    assert!(
        desk_stale
            .desktop_status
            .as_ref()
            .is_some_and(|d| d.available && !d.computer_use_ready)
    );
}

#[tokio::test]
async fn webapp_credentials_one_time_version_cache_and_live_resource_apply_store() {
    let (_dir, store) = temp_store().await;
    let node_id = Uuid::new_v4();
    let t0 = Utc::now();

    store
        .upsert_heartbeat(&sample_heartbeat(node_id, "node-gap", Vec::new()), t0)
        .await
        .expect("seed node");

    // 1. Create with webapp provisioning enabled returns one-time credentials and stores them in job payload.
    let mut create_req = sample_create_request(node_id, "hermes-web", 19320);
    create_req.profile = InstanceProfile::Desktop;
    create_req.public_url = Some("https://web.example.com".to_owned());
    create_req.webapp_username = Some("alice".to_owned());

    let created = store
        .enqueue_create_instance(create_req.clone(), "k-web-1", t0 + Duration::seconds(1))
        .await
        .expect("create with webapp");
    let creds = created
        .webapp
        .as_ref()
        .expect("one-time webapp credentials must be returned on initial create");
    assert_eq!(creds.username, "alice");
    assert!(creds.password.len() >= 24);
    assert_eq!(creds.url.as_deref(), Some("https://web.example.com"));
    assert_eq!(
        created.instance.url.as_deref(),
        Some("https://web.example.com")
    );

    // Idempotent replay must NOT re-disclose credentials.
    let replay = store
        .enqueue_create_instance(create_req, "k-web-1", t0 + Duration::seconds(2))
        .await
        .expect("replay create");
    assert_eq!(replay.job.id, created.job.id);
    assert!(
        replay.webapp.is_none(),
        "idempotent replay must omit one-time credentials"
    );

    // Claimed job payload carries provisioning username/password/url.
    let claimed = store
        .claim_next_job_for_node(node_id, t0 + Duration::seconds(3))
        .await
        .expect("claim create")
        .expect("create job");
    let create_payload: CreateInstanceJobPayload =
        serde_json::from_str(&claimed.payload_json).expect("decode create payload");
    let prov = create_payload
        .webapp
        .as_ref()
        .expect("create job payload carries webapp provisioning");
    assert_eq!(prov.username, "alice");
    assert_eq!(prov.password, creds.password);
    assert_eq!(prov.public_url.as_deref(), Some("https://web.example.com"));

    // Complete create with probed version -> persisted in DB and preserved across heartbeats with version=None.
    store
        .complete_job(
            &claimed.id,
            &JobResultRequest {
                node_id,
                status: JobResultStatus::Succeeded,
                result: Some(serde_json::json!({
                    "container_id": "cid-web",
                    "version": "1.5.0",
                    "image_digest": "sha256:digest1"
                })),
                error: None,
            },
            t0 + Duration::seconds(4),
        )
        .await
        .expect("complete create");

    // Heartbeat without version label for same image/digest preserves cached version.
    store
        .upsert_heartbeat(
            &sample_heartbeat(
                node_id,
                "node-gap",
                vec![ReportedInstance {
                    name: "hermes-web".to_owned(),
                    image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
                    state: InstanceState::Running,
                    status_text: Some("Up 1m".to_owned()),
                    health: HealthStatus::Healthy,
                    ports: Vec::new(),
                    url: Some("https://web.example.com".to_owned()),
                    version: None,
                    image_digest: Some("sha256:digest1".to_owned()),
                    image_created_at: None,
                    profile: Some(InstanceProfile::Desktop),
                    desktop_status: None,
                }],
            ),
            t0 + Duration::seconds(5),
        )
        .await
        .expect("heartbeat preserving version");

    let snap_cached = store
        .fleet_snapshot(
            t0 + Duration::seconds(5),
            Duration::seconds(DEFAULT_STALE_AFTER_SECS),
        )
        .await
        .expect("fleet snapshot");
    let web = snap_cached
        .instances
        .iter()
        .find(|i| i.name == "hermes-web")
        .expect("hermes-web present");
    assert_eq!(web.version.as_deref(), Some("1.5.0"));

    // Heartbeat reporting a different digest without version clears stale cached version.
    store
        .upsert_heartbeat(
            &sample_heartbeat(
                node_id,
                "node-gap",
                vec![ReportedInstance {
                    name: "hermes-web".to_owned(),
                    image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
                    state: InstanceState::Running,
                    status_text: Some("Up 2m".to_owned()),
                    health: HealthStatus::Healthy,
                    ports: Vec::new(),
                    url: Some("https://web.example.com".to_owned()),
                    version: None,
                    image_digest: Some("sha256:digest2".to_owned()),
                    image_created_at: None,
                    profile: Some(InstanceProfile::Desktop),
                    desktop_status: None,
                }],
            ),
            t0 + Duration::seconds(6),
        )
        .await
        .expect("heartbeat with new digest");
    let snap_cleared = store
        .fleet_snapshot(
            t0 + Duration::seconds(6),
            Duration::seconds(DEFAULT_STALE_AFTER_SECS),
        )
        .await
        .expect("fleet snapshot cleared");
    assert_eq!(
        snap_cleared
            .instances
            .iter()
            .find(|i| i.name == "hermes-web")
            .expect("hermes-web")
            .version,
        None
    );

    // 2. Live resource apply: failed job leaves revision at 1; succeeded job bumps revision to 2.
    let fail_apply = store
        .enqueue_apply_instance_resources(
            created.instance.id.as_str(),
            UpdateInstanceResourcesRequest {
                shm_bytes: Some(1024 * 1024 * 1024),
                ..Default::default()
            },
            "k-apply-fail",
            t0 + Duration::seconds(7),
        )
        .await
        .expect("enqueue shm apply");
    assert_eq!(fail_apply.kind, JobKind::UpdateResources);

    let claimed_fail_apply = store
        .claim_next_job_for_node(node_id, t0 + Duration::seconds(8))
        .await
        .expect("claim fail apply")
        .expect("fail apply job");
    let fail_apply_payload: UpdateResourcesJobPayload =
        serde_json::from_str(&claimed_fail_apply.payload_json).expect("decode apply payload");
    assert_eq!(fail_apply_payload.shm_bytes, Some(1024 * 1024 * 1024));
    assert_eq!(fail_apply_payload.target_revision, 2);

    store
        .complete_job(
            &claimed_fail_apply.id,
            &JobResultRequest {
                node_id,
                status: JobResultStatus::Failed,
                result: None,
                error: Some("shm_bytes change requires recreate".to_owned()),
            },
            t0 + Duration::seconds(9),
        )
        .await
        .expect("complete failed apply");

    let snap_after_fail_apply = store
        .fleet_snapshot(
            t0 + Duration::seconds(9),
            Duration::seconds(DEFAULT_STALE_AFTER_SECS),
        )
        .await
        .expect("snapshot after fail apply");
    assert_eq!(snap_after_fail_apply.instances[0].revision, 1);

    let ok_apply = store
        .enqueue_apply_instance_resources(
            created.instance.id.as_str(),
            UpdateInstanceResourcesRequest {
                memory_bytes: Some(4 * 1024 * 1024 * 1024),
                cpus: Some(2.0),
                shm_bytes: Some(64 * 1024 * 1024), // unchanged from current spec -> omitted in payload
                pids_limit: Some(512),
                disk_bytes: None,
            },
            "k-apply-ok",
            t0 + Duration::seconds(10),
        )
        .await
        .expect("enqueue ok apply");
    let replay_ok_apply = store
        .enqueue_apply_instance_resources(
            created.instance.id.as_str(),
            UpdateInstanceResourcesRequest {
                memory_bytes: Some(4 * 1024 * 1024 * 1024),
                cpus: Some(2.0),
                shm_bytes: Some(64 * 1024 * 1024),
                pids_limit: Some(512),
                disk_bytes: None,
            },
            "k-apply-ok",
            t0 + Duration::seconds(10),
        )
        .await
        .expect("replay ok apply");
    assert_eq!(replay_ok_apply.id, ok_apply.id);

    let claimed_ok_apply = store
        .claim_next_job_for_node(node_id, t0 + Duration::seconds(11))
        .await
        .expect("claim ok apply")
        .expect("ok apply job");
    let ok_apply_payload: UpdateResourcesJobPayload =
        serde_json::from_str(&claimed_ok_apply.payload_json).expect("decode ok apply payload");
    assert_eq!(ok_apply_payload.shm_bytes, None);
    assert_eq!(ok_apply_payload.memory_bytes, Some(4 * 1024 * 1024 * 1024));
    assert_eq!(ok_apply_payload.cpus, Some(2.0));
    assert_eq!(ok_apply_payload.pids_limit, Some(512));

    store
        .complete_job(
            &claimed_ok_apply.id,
            &JobResultRequest {
                node_id,
                status: JobResultStatus::Succeeded,
                result: Some(
                    serde_json::json!({"action": "update_resources", "applied_live": true}),
                ),
                error: None,
            },
            t0 + Duration::seconds(12),
        )
        .await
        .expect("complete ok apply");

    let snap_after_ok_apply = store
        .fleet_snapshot(
            t0 + Duration::seconds(12),
            Duration::seconds(DEFAULT_STALE_AFTER_SECS),
        )
        .await
        .expect("snapshot after ok apply");
    assert_eq!(snap_after_ok_apply.instances[0].revision, 2);
}

#[tokio::test]
async fn persists_node_hardware_metrics_history_latest_metrics_and_prunes_old_samples() {
    let (_dir, store) = temp_store().await;
    let node_id = Uuid::new_v4();
    let other_node_id = Uuid::new_v4();
    let now = Utc::now();

    assert!(
        !store
            .node_exists(node_id)
            .await
            .expect("check missing node")
    );

    let hardware = NodeHardware {
        cpu_model: Some("Intel Xeon E-2388G".to_owned()),
        physical_cores: Some(8),
        kernel_version: Some("6.8.0-45-generic".to_owned()),
        os_pretty_name: Some("Ubuntu 24.04.1 LTS".to_owned()),
        swap_total_bytes: Some(4 * 1024 * 1024 * 1024),
        disks: vec![NodeDisk {
            mount: "/".to_owned(),
            device: Some("/dev/nvme0n1p2".to_owned()),
            total_bytes: 500 * 1024 * 1024 * 1024,
            available_bytes: 300 * 1024 * 1024 * 1024,
        }],
        gpus: vec![NodeGpu {
            index: 0,
            name: "NVIDIA RTX 4090".to_owned(),
            vendor: Some("NVIDIA".to_owned()),
            memory_total_bytes: Some(24 * 1024 * 1024 * 1024),
            driver_version: Some("550.54.14".to_owned()),
        }],
    };

    // Sample older than 7 days should be pruned when a newer sample arrives.
    let stale_sample = NodeMetricSample {
        sampled_at: now - Duration::days(8),
        cpu_percent: 10.0,
        load1: 0.2,
        memory_used_bytes: 1_000,
        memory_total_bytes: 16_000,
        swap_used_bytes: 0,
        swap_total_bytes: 4_000,
        disk_used_bytes: 20_000,
        disk_total_bytes: 50_000,
        gpus: Vec::new(),
    };
    let sample_1 = NodeMetricSample {
        sampled_at: now - Duration::minutes(10),
        cpu_percent: 30.0,
        load1: 1.1,
        memory_used_bytes: 4_000,
        memory_total_bytes: 16_000,
        swap_used_bytes: 100,
        swap_total_bytes: 4_000,
        disk_used_bytes: 21_000,
        disk_total_bytes: 50_000,
        gpus: vec![NodeGpuMetric {
            index: 0,
            utilization_percent: Some(50.0),
            memory_used_bytes: Some(6_000),
            memory_total_bytes: Some(24_000),
            temperature_c: Some(55.0),
        }],
    };
    let sample_2 = NodeMetricSample {
        sampled_at: now - Duration::minutes(1),
        cpu_percent: 65.0,
        load1: 2.4,
        memory_used_bytes: 8_000,
        memory_total_bytes: 16_000,
        swap_used_bytes: 200,
        swap_total_bytes: 4_000,
        disk_used_bytes: 22_000,
        disk_total_bytes: 50_000,
        gpus: vec![NodeGpuMetric {
            index: 0,
            utilization_percent: Some(90.0),
            memory_used_bytes: Some(12_000),
            memory_total_bytes: Some(24_000),
            temperature_c: Some(71.0),
        }],
    };

    let mut hb_old = sample_heartbeat(node_id, "node-hw", Vec::new());
    hb_old.node.hardware = hardware.clone();
    hb_old.metrics = Some(stale_sample);
    store
        .upsert_heartbeat(&hb_old, now - Duration::days(8))
        .await
        .expect("upsert old sample");

    let mut hb1 = sample_heartbeat(node_id, "node-hw", Vec::new());
    hb1.node.hardware = hardware.clone();
    hb1.metrics = Some(sample_1.clone());
    store
        .upsert_heartbeat(&hb1, now - Duration::minutes(10))
        .await
        .expect("upsert sample 1");

    let mut hb2 = sample_heartbeat(node_id, "node-hw", Vec::new());
    hb2.node.hardware = hardware.clone();
    hb2.metrics = Some(sample_2.clone());
    store
        .upsert_heartbeat(&hb2, now)
        .await
        .expect("upsert sample 2");

    // Second node without metrics keeps latest_metrics = None.
    store
        .upsert_heartbeat(
            &sample_heartbeat(other_node_id, "node-no-metrics", Vec::new()),
            now,
        )
        .await
        .expect("upsert second node");

    assert!(
        store
            .node_exists(node_id)
            .await
            .expect("check existing node")
    );

    let history = store
        .node_metrics_since(node_id, now - Duration::days(30))
        .await
        .expect("query metrics history");
    assert_eq!(history.len(), 2, "8-day-old sample must be pruned");
    assert!((history[0].cpu_percent - 30.0).abs() < 1e-6);
    assert!((history[1].cpu_percent - 65.0).abs() < 1e-6);
    assert_eq!(history[1].gpus.len(), 1);
    assert_eq!(history[1].gpus[0].temperature_c, Some(71.0));

    let recent_only = store
        .node_metrics_since(node_id, now - Duration::minutes(5))
        .await
        .expect("query recent metrics");
    assert_eq!(recent_only.len(), 1);
    assert!((recent_only[0].cpu_percent - 65.0).abs() < 1e-6);

    let snap = store
        .fleet_snapshot(now, Duration::seconds(DEFAULT_STALE_AFTER_SECS))
        .await
        .expect("fleet snapshot");
    let hw_node = snap
        .nodes
        .iter()
        .find(|n| n.id == node_id)
        .expect("hw node present");
    assert_eq!(hw_node.hardware, hardware);
    let latest = hw_node
        .latest_metrics
        .as_ref()
        .expect("latest metrics present");
    assert!((latest.cpu_percent - 65.0).abs() < 1e-6);
    assert_eq!(latest.memory_used_bytes, 8_000);
    assert_eq!(latest.gpus.len(), 1);

    let plain_node = snap
        .nodes
        .iter()
        .find(|n| n.id == other_node_id)
        .expect("second node present");
    assert_eq!(plain_node.hardware, NodeHardware::default());
    assert_eq!(plain_node.latest_metrics, None);
}
