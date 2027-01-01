//! Node host metrics history (`GET /api/v1/nodes/{id}/metrics`) and owner-only per-node agent
//! credential lifecycle routes (`/api/v1/nodes/{id}/credentials*`).

use std::collections::BTreeMap;

use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use backplane_domain::{
    ApiErrorBody, AuditOutcome, NodeCredentialIssuedResponse, NodeCredentialsListResponse,
    NodeGpuMetric, NodeId, NodeMetricSample, NodeMetricsResponse, RevokeNodeCredentialsResponse,
    derive_agent_secret_hash,
};
use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::AuthContext;
use crate::crypto::generate_agent_secret_token;
use crate::db::AuditEventInput;
use crate::error::ApiError;

/// Query parameters for `GET /api/v1/nodes/{id}/metrics`.
#[derive(Debug, Default, Deserialize)]
pub struct NodeMetricsQuery {
    /// Time window selector (`1h`, `6h`, `24h`, or `7d`; defaults to `24h`).
    pub range: Option<String>,
}

/// Supported time windows for host metric history queries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MetricsRange {
    /// Past 1 hour at 1-minute resolution.
    OneHour,
    /// Past 6 hours at 1-minute resolution.
    SixHours,
    /// Past 24 hours at 5-minute resolution.
    TwentyFourHours,
    /// Past 7 days at 30-minute resolution.
    SevenDays,
}

impl MetricsRange {
    /// Parses an optional query string range into a canonical [`MetricsRange`].
    pub(crate) fn parse(raw: Option<&str>) -> Result<Self, ApiError> {
        match raw {
            None | Some("24h") => Ok(Self::TwentyFourHours),
            Some("1h") => Ok(Self::OneHour),
            Some("6h") => Ok(Self::SixHours),
            Some("7d") => Ok(Self::SevenDays),
            Some(other) => Err(ApiError::bad_request(
                "invalid_range",
                format!("unsupported metrics range '{other}'; expected one of 1h, 6h, 24h, 7d"),
            )),
        }
    }

    #[must_use]
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::OneHour => "1h",
            Self::SixHours => "6h",
            Self::TwentyFourHours => "24h",
            Self::SevenDays => "7d",
        }
    }

    #[must_use]
    pub(crate) const fn duration(self) -> Duration {
        match self {
            Self::OneHour => Duration::hours(1),
            Self::SixHours => Duration::hours(6),
            Self::TwentyFourHours => Duration::hours(24),
            Self::SevenDays => Duration::days(7),
        }
    }

    #[must_use]
    pub(crate) const fn bucket_seconds(self) -> u32 {
        match self {
            Self::OneHour | Self::SixHours => 60,
            Self::TwentyFourHours => 300,
            Self::SevenDays => 1800,
        }
    }
}

/// Returns downsampled host utilization metrics for a node over the requested time window.
#[utoipa::path(
    get,
    path = "/api/v1/nodes/{id}/metrics",
    tag = "nodes",
    operation_id = "getNodeMetrics",
    security(("sessionCookie" = []), ("basicAuth" = [])),
    params(
        ("id" = String, Path, description = "Node UUID"),
        ("range" = Option<String>, Query, description = "Time range (`1h`, `6h`, `24h`, or `7d`; defaults to `24h`)")
    ),
    responses(
        (status = 200, description = "Downsampled host metrics history for the node", body = NodeMetricsResponse),
        (status = 400, description = "Invalid node UUID or unsupported range parameter", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credentials", body = ApiErrorBody),
        (status = 404, description = "Node not found", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn get_node_metrics(
    State(state): State<AppState>,
    Path(id): Path<String>,
    query: Result<Query<NodeMetricsQuery>, QueryRejection>,
) -> Result<Json<NodeMetricsResponse>, ApiError> {
    let node_id = Uuid::parse_str(id.trim()).map_err(|_| {
        ApiError::bad_request(
            "invalid_node_id",
            format!("node id '{id}' is not a valid UUID"),
        )
    })?;

    let Query(params) =
        query.map_err(|err| ApiError::bad_request("invalid_query", err.to_string()))?;
    let range = MetricsRange::parse(params.range.as_deref())?;

    if !state.store.node_exists(node_id).await? {
        return Err(ApiError::not_found(format!(
            "node '{node_id}' was not found"
        )));
    }

    let now = Utc::now();
    let since = now - range.duration();
    let raw_samples = state.store.node_metrics_since(node_id, since).await?;
    let bucket_seconds = range.bucket_seconds();
    let samples = downsample_samples(&raw_samples, bucket_seconds);

    Ok(Json(NodeMetricsResponse {
        node_id,
        range: range.as_str().to_owned(),
        bucket_seconds,
        samples,
    }))
}

fn parse_node_id_param(id: &str) -> Result<NodeId, ApiError> {
    Uuid::parse_str(id.trim()).map_err(|_| {
        ApiError::bad_request(
            "invalid_node_id",
            format!("node id '{id}' is not a valid UUID"),
        )
    })
}

/// Lists per-node agent credential metadata for `id` (`owner` role only).
///
/// Plaintext tokens and SHA-256 secret hashes are never returned by this endpoint.
#[utoipa::path(
    get,
    path = "/api/v1/nodes/{id}/credentials",
    tag = "nodes",
    operation_id = "getNodeCredentials",
    security(("sessionCookie" = []), ("basicAuth" = [])),
    params(
        ("id" = String, Path, description = "Node UUID")
    ),
    responses(
        (status = 200, description = "Per-node agent credential metadata (secrets never exposed)", body = NodeCredentialsListResponse),
        (status = 400, description = "Invalid node UUID", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credentials", body = ApiErrorBody),
        (status = 403, description = "Owner role required", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn get_node_credentials(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<NodeCredentialsListResponse>, ApiError> {
    let node_id = parse_node_id_param(&id)?;
    let credentials = state.store.list_node_credentials(node_id).await?;
    Ok(Json(NodeCredentialsListResponse {
        node_id,
        credentials,
    }))
}

/// Generates a new active per-node agent credential for `id` (`owner` role only) and returns the
/// plaintext token **once**.
///
/// Only the SHA-256 hash is persisted in SQLite (`agent_node_credentials`); the plaintext secret
/// is never stored, logged, or returned again. Fails with `409 Conflict` if `id` already has an
/// active credential (use `POST /api/v1/nodes/{id}/credentials/rotate` instead).
#[utoipa::path(
    post,
    path = "/api/v1/nodes/{id}/credentials",
    tag = "nodes",
    operation_id = "postNodeCredentials",
    security(("sessionCookie" = []), ("basicAuth" = [])),
    params(
        ("id" = String, Path, description = "Node UUID")
    ),
    responses(
        (status = 201, description = "Per-node agent credential created; plaintext token returned once", body = NodeCredentialIssuedResponse),
        (status = 400, description = "Invalid node UUID", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credentials", body = ApiErrorBody),
        (status = 403, description = "Owner role required, invalid CSRF token, or mismatched Origin", body = ApiErrorBody),
        (status = 409, description = "Node already has an active credential", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn post_node_credentials(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<NodeCredentialIssuedResponse>), ApiError> {
    let node_id = parse_node_id_param(&id)?;
    let now = Utc::now();
    let token_id = Uuid::new_v4().to_string();
    let raw_token = generate_agent_secret_token();
    let secret_hash = derive_agent_secret_hash(&raw_token);

    match state
        .store
        .create_node_credential(node_id, &token_id, &secret_hash, now)
        .await
    {
        Ok(credential) => {
            state
                .record_audit(AuditEventInput {
                    at: now,
                    actor: auth.user,
                    role: Some(auth.role),
                    action: "agent.credential.create".to_owned(),
                    target: Some(node_id.to_string()),
                    outcome: AuditOutcome::Success,
                    ip: Some(auth.client_ip),
                    details: Some(serde_json::json!({
                        "node_id": node_id,
                        "token_id": credential.id,
                    })),
                })
                .await;

            tracing::info!(
                node_id = %node_id,
                token_id = %credential.id,
                "provisioned per-node agent credential"
            );

            Ok((
                StatusCode::CREATED,
                Json(NodeCredentialIssuedResponse {
                    credential,
                    token: raw_token,
                }),
            ))
        }
        Err(err) => {
            state
                .record_audit(AuditEventInput {
                    at: now,
                    actor: auth.user,
                    role: Some(auth.role),
                    action: "agent.credential.create".to_owned(),
                    target: Some(node_id.to_string()),
                    outcome: AuditOutcome::Failure,
                    ip: Some(auth.client_ip),
                    details: Some(serde_json::json!({
                        "node_id": node_id,
                        "error": err.to_string(),
                    })),
                })
                .await;
            Err(ApiError::from(err))
        }
    }
}

/// Rotates the active per-node agent credential for `id` (`owner` role only), atomically revoking
/// prior active credentials and returning the new plaintext token **once**.
#[utoipa::path(
    post,
    path = "/api/v1/nodes/{id}/credentials/rotate",
    tag = "nodes",
    operation_id = "postRotateNodeCredentials",
    security(("sessionCookie" = []), ("basicAuth" = [])),
    params(
        ("id" = String, Path, description = "Node UUID")
    ),
    responses(
        (status = 200, description = "Per-node agent credential rotated; new plaintext token returned once", body = NodeCredentialIssuedResponse),
        (status = 400, description = "Invalid node UUID", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credentials", body = ApiErrorBody),
        (status = 403, description = "Owner role required, invalid CSRF token, or mismatched Origin", body = ApiErrorBody),
        (status = 404, description = "No active credential found for node", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn post_rotate_node_credentials(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<NodeCredentialIssuedResponse>), ApiError> {
    let node_id = parse_node_id_param(&id)?;
    let now = Utc::now();
    let new_token_id = Uuid::new_v4().to_string();
    let raw_token = generate_agent_secret_token();
    let new_secret_hash = derive_agent_secret_hash(&raw_token);

    match state
        .store
        .rotate_node_credential(node_id, &new_token_id, &new_secret_hash, now)
        .await
    {
        Ok((credential, revoked_count)) => {
            state
                .record_audit(AuditEventInput {
                    at: now,
                    actor: auth.user,
                    role: Some(auth.role),
                    action: "agent.credential.rotate".to_owned(),
                    target: Some(node_id.to_string()),
                    outcome: AuditOutcome::Success,
                    ip: Some(auth.client_ip),
                    details: Some(serde_json::json!({
                        "node_id": node_id,
                        "token_id": credential.id,
                        "revoked_count": revoked_count,
                    })),
                })
                .await;

            tracing::info!(
                node_id = %node_id,
                token_id = %credential.id,
                revoked_count = revoked_count,
                "rotated per-node agent credential"
            );

            Ok((
                StatusCode::OK,
                Json(NodeCredentialIssuedResponse {
                    credential,
                    token: raw_token,
                }),
            ))
        }
        Err(err) => {
            state
                .record_audit(AuditEventInput {
                    at: now,
                    actor: auth.user,
                    role: Some(auth.role),
                    action: "agent.credential.rotate".to_owned(),
                    target: Some(node_id.to_string()),
                    outcome: AuditOutcome::Failure,
                    ip: Some(auth.client_ip),
                    details: Some(serde_json::json!({
                        "node_id": node_id,
                        "error": err.to_string(),
                    })),
                })
                .await;
            Err(ApiError::from(err))
        }
    }
}

/// Revokes all active per-node agent credentials for `id` (`owner` role only).
#[utoipa::path(
    delete,
    path = "/api/v1/nodes/{id}/credentials",
    tag = "nodes",
    operation_id = "deleteNodeCredentials",
    security(("sessionCookie" = []), ("basicAuth" = [])),
    params(
        ("id" = String, Path, description = "Node UUID")
    ),
    responses(
        (status = 200, description = "Node agent credentials revoked", body = RevokeNodeCredentialsResponse),
        (status = 400, description = "Invalid node UUID", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credentials", body = ApiErrorBody),
        (status = 403, description = "Owner role required, invalid CSRF token, or mismatched Origin", body = ApiErrorBody),
        (status = 404, description = "No credentials found for node", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn delete_node_credentials(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<RevokeNodeCredentialsResponse>), ApiError> {
    let node_id = parse_node_id_param(&id)?;
    let now = Utc::now();

    match state.store.revoke_node_credentials(node_id, now).await {
        Ok(revoked_count) => {
            state
                .record_audit(AuditEventInput {
                    at: now,
                    actor: auth.user,
                    role: Some(auth.role),
                    action: "agent.credential.revoke".to_owned(),
                    target: Some(node_id.to_string()),
                    outcome: AuditOutcome::Success,
                    ip: Some(auth.client_ip),
                    details: Some(serde_json::json!({
                        "node_id": node_id,
                        "revoked_count": revoked_count,
                    })),
                })
                .await;

            tracing::info!(
                node_id = %node_id,
                revoked_count = revoked_count,
                "revoked per-node agent credentials"
            );

            Ok((
                StatusCode::OK,
                Json(RevokeNodeCredentialsResponse {
                    ok: true,
                    node_id,
                    revoked_count,
                }),
            ))
        }
        Err(err) => {
            state
                .record_audit(AuditEventInput {
                    at: now,
                    actor: auth.user,
                    role: Some(auth.role),
                    action: "agent.credential.revoke".to_owned(),
                    target: Some(node_id.to_string()),
                    outcome: AuditOutcome::Failure,
                    ip: Some(auth.client_ip),
                    details: Some(serde_json::json!({
                        "node_id": node_id,
                        "error": err.to_string(),
                    })),
                })
                .await;
            Err(ApiError::from(err))
        }
    }
}

#[derive(Default)]
struct GpuBucketAcc {
    utilization_sum: f64,
    utilization_count: u64,
    memory_used_sum: u128,
    memory_used_count: u64,
    memory_total_sum: u128,
    memory_total_count: u64,
    temperature_sum: f64,
    temperature_count: u64,
}

#[derive(Default)]
struct SampleBucketAcc {
    count: u64,
    cpu_percent_sum: f64,
    load1_sum: f64,
    memory_used_sum: u128,
    memory_total_sum: u128,
    swap_used_sum: u128,
    swap_total_sum: u128,
    disk_used_sum: u128,
    disk_total_sum: u128,
    gpus: BTreeMap<u32, GpuBucketAcc>,
}

/// Aggregates raw [`NodeMetricSample`] records into fixed UTC time buckets by averaging numeric
/// fields across samples falling in the same bucket.
///
/// Output samples are ordered ascending by bucket start timestamp; empty buckets are omitted.
#[must_use]
pub(crate) fn downsample_samples(
    samples: &[NodeMetricSample],
    bucket_seconds: u32,
) -> Vec<NodeMetricSample> {
    if bucket_seconds == 0 {
        return samples.to_vec();
    }

    let bucket_i64 = i64::from(bucket_seconds);
    let mut buckets: BTreeMap<i64, SampleBucketAcc> = BTreeMap::new();

    for sample in samples {
        let ts = sample.sampled_at.timestamp();
        let bucket_start = ts.div_euclid(bucket_i64) * bucket_i64;
        let acc = buckets.entry(bucket_start).or_default();
        acc.count = acc.count.saturating_add(1);
        acc.cpu_percent_sum += sample.cpu_percent;
        acc.load1_sum += sample.load1;
        acc.memory_used_sum += u128::from(sample.memory_used_bytes);
        acc.memory_total_sum += u128::from(sample.memory_total_bytes);
        acc.swap_used_sum += u128::from(sample.swap_used_bytes);
        acc.swap_total_sum += u128::from(sample.swap_total_bytes);
        acc.disk_used_sum += u128::from(sample.disk_used_bytes);
        acc.disk_total_sum += u128::from(sample.disk_total_bytes);

        for gpu in &sample.gpus {
            let gpu_acc = acc.gpus.entry(gpu.index).or_default();
            if let Some(util) = gpu.utilization_percent.filter(|v| v.is_finite()) {
                gpu_acc.utilization_sum += util;
                gpu_acc.utilization_count = gpu_acc.utilization_count.saturating_add(1);
            }
            if let Some(used) = gpu.memory_used_bytes {
                gpu_acc.memory_used_sum += u128::from(used);
                gpu_acc.memory_used_count = gpu_acc.memory_used_count.saturating_add(1);
            }
            if let Some(total) = gpu.memory_total_bytes {
                gpu_acc.memory_total_sum += u128::from(total);
                gpu_acc.memory_total_count = gpu_acc.memory_total_count.saturating_add(1);
            }
            if let Some(temp) = gpu.temperature_c.filter(|v| v.is_finite()) {
                gpu_acc.temperature_sum += temp;
                gpu_acc.temperature_count = gpu_acc.temperature_count.saturating_add(1);
            }
        }
    }

    buckets
        .into_iter()
        .filter_map(|(bucket_ts, acc)| {
            if acc.count == 0 {
                return None;
            }
            let sampled_at = DateTime::from_timestamp(bucket_ts, 0)?;
            let count_f = acc.count as f64;
            let count_u128 = u128::from(acc.count);

            let gpus = acc
                .gpus
                .into_iter()
                .map(|(index, gacc)| NodeGpuMetric {
                    index,
                    utilization_percent: (gacc.utilization_count > 0)
                        .then_some(gacc.utilization_sum / gacc.utilization_count as f64),
                    memory_used_bytes: (gacc.memory_used_count > 0).then(|| {
                        u64::try_from(gacc.memory_used_sum / u128::from(gacc.memory_used_count))
                            .unwrap_or(u64::MAX)
                    }),
                    memory_total_bytes: (gacc.memory_total_count > 0).then(|| {
                        u64::try_from(gacc.memory_total_sum / u128::from(gacc.memory_total_count))
                            .unwrap_or(u64::MAX)
                    }),
                    temperature_c: (gacc.temperature_count > 0)
                        .then_some(gacc.temperature_sum / gacc.temperature_count as f64),
                })
                .collect();

            Some(NodeMetricSample {
                sampled_at,
                cpu_percent: acc.cpu_percent_sum / count_f,
                load1: acc.load1_sum / count_f,
                memory_used_bytes: u64::try_from(acc.memory_used_sum / count_u128)
                    .unwrap_or(u64::MAX),
                memory_total_bytes: u64::try_from(acc.memory_total_sum / count_u128)
                    .unwrap_or(u64::MAX),
                swap_used_bytes: u64::try_from(acc.swap_used_sum / count_u128).unwrap_or(u64::MAX),
                swap_total_bytes: u64::try_from(acc.swap_total_sum / count_u128)
                    .unwrap_or(u64::MAX),
                disk_used_bytes: u64::try_from(acc.disk_used_sum / count_u128).unwrap_or(u64::MAX),
                disk_total_bytes: u64::try_from(acc.disk_total_sum / count_u128)
                    .unwrap_or(u64::MAX),
                gpus,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    #[test]
    fn parses_supported_ranges_and_rejects_unknown_values() {
        assert_eq!(
            MetricsRange::parse(None).expect("default range"),
            MetricsRange::TwentyFourHours
        );
        assert_eq!(
            MetricsRange::parse(Some("1h")).expect("1h"),
            MetricsRange::OneHour
        );
        assert_eq!(MetricsRange::OneHour.duration(), Duration::hours(1));
        assert_eq!(MetricsRange::OneHour.bucket_seconds(), 60);

        assert_eq!(
            MetricsRange::parse(Some("6h")).expect("6h"),
            MetricsRange::SixHours
        );
        assert_eq!(MetricsRange::SixHours.duration(), Duration::hours(6));
        assert_eq!(MetricsRange::SixHours.bucket_seconds(), 60);

        assert_eq!(
            MetricsRange::parse(Some("24h")).expect("24h"),
            MetricsRange::TwentyFourHours
        );
        assert_eq!(
            MetricsRange::TwentyFourHours.duration(),
            Duration::hours(24)
        );
        assert_eq!(MetricsRange::TwentyFourHours.bucket_seconds(), 300);

        assert_eq!(
            MetricsRange::parse(Some("7d")).expect("7d"),
            MetricsRange::SevenDays
        );
        assert_eq!(MetricsRange::SevenDays.duration(), Duration::days(7));
        assert_eq!(MetricsRange::SevenDays.bucket_seconds(), 1800);

        for invalid in ["", "2h", "30m", "30d", "all", "24H"] {
            assert!(
                MetricsRange::parse(Some(invalid)).is_err(),
                "range {invalid:?} must be rejected"
            );
        }
    }

    #[test]
    fn downsamples_into_fixed_utc_buckets_and_averages_non_null_gpu_fields() {
        let b0_s1 = Utc
            .with_ymd_and_hms(2026, 12, 30, 10, 1, 15)
            .single()
            .expect("valid timestamp");
        let b0_s2 = Utc
            .with_ymd_and_hms(2026, 12, 30, 10, 4, 59)
            .single()
            .expect("valid timestamp");
        // Skip bucket 10:05..10:10 to verify no empty buckets are fabricated.
        let b2_s1 = Utc
            .with_ymd_and_hms(2026, 12, 30, 10, 12, 30)
            .single()
            .expect("valid timestamp");

        let samples = vec![
            NodeMetricSample {
                sampled_at: b0_s1,
                cpu_percent: 20.0,
                load1: 1.0,
                memory_used_bytes: 1_000,
                memory_total_bytes: 4_000,
                swap_used_bytes: 100,
                swap_total_bytes: 500,
                disk_used_bytes: 10_000,
                disk_total_bytes: 50_000,
                gpus: vec![
                    NodeGpuMetric {
                        index: 0,
                        utilization_percent: Some(40.0),
                        memory_used_bytes: Some(2_000),
                        memory_total_bytes: Some(8_000),
                        temperature_c: None,
                    },
                    NodeGpuMetric {
                        index: 1,
                        utilization_percent: None,
                        memory_used_bytes: None,
                        memory_total_bytes: None,
                        temperature_c: None,
                    },
                ],
            },
            NodeMetricSample {
                sampled_at: b0_s2,
                cpu_percent: 60.0,
                load1: 3.0,
                memory_used_bytes: 3_000,
                memory_total_bytes: 4_000,
                swap_used_bytes: 300,
                swap_total_bytes: 500,
                disk_used_bytes: 20_000,
                disk_total_bytes: 50_000,
                gpus: vec![NodeGpuMetric {
                    index: 0,
                    utilization_percent: Some(80.0),
                    memory_used_bytes: None,
                    memory_total_bytes: Some(8_000),
                    temperature_c: Some(62.0),
                }],
            },
            NodeMetricSample {
                sampled_at: b2_s1,
                cpu_percent: 10.0,
                load1: 0.5,
                memory_used_bytes: 2_000,
                memory_total_bytes: 4_000,
                swap_used_bytes: 0,
                swap_total_bytes: 500,
                disk_used_bytes: 15_000,
                disk_total_bytes: 50_000,
                gpus: Vec::new(),
            },
        ];

        let downsampled = downsample_samples(&samples, 300);
        assert_eq!(downsampled.len(), 2);

        let first = &downsampled[0];
        assert_eq!(
            first.sampled_at,
            Utc.with_ymd_and_hms(2026, 12, 30, 10, 0, 0)
                .single()
                .expect("valid timestamp")
        );
        assert!((first.cpu_percent - 40.0).abs() < 1e-6);
        assert!((first.load1 - 2.0).abs() < 1e-6);
        assert_eq!(first.memory_used_bytes, 2_000);
        assert_eq!(first.memory_total_bytes, 4_000);
        assert_eq!(first.swap_used_bytes, 200);
        assert_eq!(first.swap_total_bytes, 500);
        assert_eq!(first.disk_used_bytes, 15_000);
        assert_eq!(first.disk_total_bytes, 50_000);
        assert_eq!(first.gpus.len(), 2);
        assert_eq!(first.gpus[0].index, 0);
        assert_eq!(first.gpus[0].utilization_percent, Some(60.0));
        assert_eq!(first.gpus[0].memory_used_bytes, Some(2_000));
        assert_eq!(first.gpus[0].memory_total_bytes, Some(8_000));
        assert_eq!(first.gpus[0].temperature_c, Some(62.0));
        assert_eq!(first.gpus[1].index, 1);
        assert_eq!(first.gpus[1].utilization_percent, None);
        assert_eq!(first.gpus[1].memory_used_bytes, None);
        assert_eq!(first.gpus[1].memory_total_bytes, None);
        assert_eq!(first.gpus[1].temperature_c, None);

        let second = &downsampled[1];
        assert_eq!(
            second.sampled_at,
            Utc.with_ymd_and_hms(2026, 12, 30, 10, 10, 0)
                .single()
                .expect("valid timestamp")
        );
        assert!((second.cpu_percent - 10.0).abs() < 1e-6);
        assert!(second.gpus.is_empty());
    }
}
