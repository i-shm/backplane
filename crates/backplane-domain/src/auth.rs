//! Authentication, RBAC role/permission, session, and audit log API models.

use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::error::DomainError;
use crate::model::NodeId;

/// Coarse-grained RBAC role assigned to an authenticated Backplane console/API principal.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Full administrative control including instance creation, updates, resource edits,
    /// session revocation, and audit log inspection.
    Owner,
    /// Operational lifecycle control (`start`, `stop`, `restart`, `remove`, `archive`, `export`)
    /// plus read access and archive artifact downloads.
    Operator,
    /// Support access: read access plus future terminal, screen, and file inspection actions.
    Support,
    /// Read-only access to fleet inventory, node metrics, job status, and OpenAPI metadata.
    Viewer,
}

/// Logical authorization capability checked by control-plane RBAC middleware.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Permission {
    /// Read-only fleet, node metrics, job inspection, and OpenAPI routes.
    Read,
    /// Managed instance lifecycle mutations (`start`, `stop`, `restart`, `delete`, `archive`, `export`).
    InstanceLifecycle,
    /// Download ZIP archive/export artifacts produced by archive or export jobs.
    DownloadArtifact,
    /// Privileged instance administration (create, image update, resource limit edits/apply).
    InstanceAdmin,
    /// Future support-scoped access (terminal, screen, file operations; no endpoints yet).
    SupportAccess,
    /// Read security and mutation audit events (`GET /api/v1/audit`).
    AuditRead,
    /// Revoke arbitrary admin sessions (`POST /auth/sessions/{id}/revoke`).
    ManageSessions,
    /// Provision, list, rotate, and revoke per-node agent credentials (`/api/v1/nodes/{id}/credentials*`).
    ManageNodeCredentials,
}

impl Permission {
    /// Returns a stable machine-readable permission name for audit logs and diagnostics.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::InstanceLifecycle => "instance_lifecycle",
            Self::DownloadArtifact => "download_artifact",
            Self::InstanceAdmin => "instance_admin",
            Self::SupportAccess => "support_access",
            Self::AuditRead => "audit_read",
            Self::ManageSessions => "manage_sessions",
            Self::ManageNodeCredentials => "manage_node_credentials",
        }
    }
}

impl fmt::Display for Permission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Role {
    /// Returns the canonical snake_case wire and storage representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Operator => "operator",
            Self::Support => "support",
            Self::Viewer => "viewer",
        }
    }

    /// Evaluates whether this role grants `permission`.
    #[must_use]
    pub const fn can(self, permission: Permission) -> bool {
        match self {
            Self::Owner => true,
            Self::Operator => matches!(
                permission,
                Permission::Read | Permission::InstanceLifecycle | Permission::DownloadArtifact
            ),
            Self::Support => matches!(permission, Permission::Read | Permission::SupportAccess),
            Self::Viewer => matches!(permission, Permission::Read),
        }
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Role {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "owner" => Ok(Self::Owner),
            "operator" => Ok(Self::Operator),
            "support" => Ok(Self::Support),
            "viewer" => Ok(Self::Viewer),
            _ => Err(DomainError::InvalidRole {
                value: s.to_owned(),
            }),
        }
    }
}

/// Mechanism used to authenticate the current request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AuthMethod {
    /// Authenticated via an `HttpOnly` `backplane_session` cookie.
    Session,
    /// Authenticated via legacy HTTP Basic credentials (CSRF-exempt for automation).
    Basic,
}

impl AuthMethod {
    /// Returns the canonical snake_case wire representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Basic => "basic",
        }
    }
}

impl fmt::Display for AuthMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Request body for `POST /auth/login`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LoginRequest {
    /// Account username.
    pub username: String,
    /// Account password (never logged or echoed).
    pub password: String,
}

impl fmt::Debug for LoginRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginRequest")
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

/// Authenticated session details returned by `POST /auth/login` and `GET /auth/session`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SessionInfo {
    /// Opaque session identifier (present for cookie sessions; omitted for Basic auth).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Authenticated username.
    pub user: String,
    /// Effective RBAC role.
    pub role: Role,
    /// Authentication method (`session` or `basic`).
    pub auth_method: AuthMethod,
    /// Session-bound CSRF token required in `X-CSRF-Token` for cookie-authenticated writes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub csrf_token: Option<String>,
    /// Session creation timestamp (present for cookie sessions).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<DateTime<Utc>>,
    /// Absolute session expiration timestamp (present for cookie sessions).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime<Utc>>,
    /// Sliding idle expiration timestamp based on last activity (present for cookie sessions).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_expires_at: Option<DateTime<Utc>>,
}

impl fmt::Debug for SessionInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionInfo")
            .field("session_id", &self.session_id)
            .field("user", &self.user)
            .field("role", &self.role)
            .field("auth_method", &self.auth_method)
            .field(
                "csrf_token",
                &self.csrf_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("created_at", &self.created_at)
            .field("expires_at", &self.expires_at)
            .field("idle_expires_at", &self.idle_expires_at)
            .finish()
    }
}

/// Outcome classification recorded on an [`AuditEvent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AuditOutcome {
    /// Action completed successfully.
    Success,
    /// Action failed (for example invalid credentials or store rejection).
    Failure,
    /// Action was rejected by authorization, CSRF, or Origin policy.
    Denied,
    /// Login attempt was rejected because the actor/IP is temporarily locked out.
    LockedOut,
}

impl AuditOutcome {
    /// Returns the canonical snake_case wire and storage representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Failure => "failure",
            Self::Denied => "denied",
            Self::LockedOut => "locked_out",
        }
    }
}

impl fmt::Display for AuditOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AuditOutcome {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "success" => Ok(Self::Success),
            "failure" => Ok(Self::Failure),
            "denied" => Ok(Self::Denied),
            "locked_out" => Ok(Self::LockedOut),
            _ => Err(DomainError::InvalidAuditOutcome {
                value: s.to_owned(),
            }),
        }
    }
}

/// Persistent security and mutation audit record returned by `GET /api/v1/audit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AuditEvent {
    /// Monotonic audit event sequence identifier.
    pub id: i64,
    /// UTC timestamp when the event was recorded.
    pub at: DateTime<Utc>,
    /// Username or principal that initiated the action.
    pub actor: String,
    /// Effective RBAC role of the actor when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
    /// Structured action name (for example `auth.login`, `instance.create`, `rbac.denied`).
    pub action: String,
    /// Target identifier (such as an instance ID, session ID, or HTTP route).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// Outcome classification (`success`, `failure`, `denied`, `locked_out`).
    pub outcome: AuditOutcome,
    /// Client IP address observed by the control plane, if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ip: Option<String>,
    /// Structured, non-secret diagnostic details associated with the event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

/// Paginated audit log query response returned by `GET /api/v1/audit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AuditLogResponse {
    /// Matching audit events ordered newest-first.
    pub events: Vec<AuditEvent>,
    /// Applied maximum page size.
    pub limit: u32,
    /// Applied pagination offset.
    pub offset: u64,
    /// Total matching audit events across all pages.
    pub total: u64,
}

/// Lifecycle state of a per-node agent credential stored in `agent_node_credentials`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum NodeCredentialStatus {
    /// Credential is active and accepted for `/api/v1/agents/*` HMAC-SHA256 authentication.
    Active,
    /// Credential has been revoked or rotated out and is permanently rejected.
    Revoked,
}

impl NodeCredentialStatus {
    /// Returns the canonical snake_case wire and storage representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Revoked => "revoked",
        }
    }
}

impl fmt::Display for NodeCredentialStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for NodeCredentialStatus {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "active" => Ok(Self::Active),
            "revoked" => Ok(Self::Revoked),
            _ => Err(DomainError::InvalidNodeCredentialStatus {
                value: s.to_owned(),
            }),
        }
    }
}

/// Public metadata for a per-node agent credential (never exposes the plaintext token or hash).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct NodeCredentialSummary {
    /// Unique credential token identifier.
    pub id: String,
    /// Node UUID bound to this credential.
    #[schema(value_type = String, format = Uuid)]
    pub node_id: NodeId,
    /// Lifecycle status (`active` or `revoked`).
    pub status: NodeCredentialStatus,
    /// UTC timestamp when the credential was created.
    pub created_at: DateTime<Utc>,
    /// UTC timestamp when the credential was rotated, if applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotated_at: Option<DateTime<Utc>>,
    /// UTC timestamp when the credential was revoked, if applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<DateTime<Utc>>,
    /// UTC timestamp when this credential last authenticated a node agent request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<DateTime<Utc>>,
}

/// Response returned once by `POST /api/v1/nodes/{id}/credentials` and
/// `POST /api/v1/nodes/{id}/credentials/rotate`.
///
/// The plaintext `token` is never persisted in SQLite, never logged, and never returned again.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct NodeCredentialIssuedResponse {
    /// Persisted credential metadata (without secret material).
    pub credential: NodeCredentialSummary,
    /// One-time plaintext per-node agent secret token.
    pub token: String,
}

impl fmt::Debug for NodeCredentialIssuedResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NodeCredentialIssuedResponse")
            .field("credential", &self.credential)
            .field("token", &"[REDACTED]")
            .finish()
    }
}

/// Response returned by `GET /api/v1/nodes/{id}/credentials` listing metadata only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct NodeCredentialsListResponse {
    /// Target node UUID.
    #[schema(value_type = String, format = Uuid)]
    pub node_id: NodeId,
    /// Credential metadata ordered newest-first (never contains plaintext secrets or hashes).
    pub credentials: Vec<NodeCredentialSummary>,
}

/// Response returned by `DELETE /api/v1/nodes/{id}/credentials`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RevokeNodeCredentialsResponse {
    /// Always `true` when revocation succeeded.
    pub ok: bool,
    /// Target node UUID.
    #[schema(value_type = String, format = Uuid)]
    pub node_id: NodeId,
    /// Number of previously active credentials revoked by this operation.
    pub revoked_count: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_permissions_match_security_policy() {
        for perm in [
            Permission::Read,
            Permission::InstanceLifecycle,
            Permission::DownloadArtifact,
            Permission::InstanceAdmin,
            Permission::SupportAccess,
            Permission::AuditRead,
            Permission::ManageSessions,
            Permission::ManageNodeCredentials,
        ] {
            assert!(Role::Owner.can(perm), "owner must have {perm}");
        }

        assert!(Role::Operator.can(Permission::Read));
        assert!(Role::Operator.can(Permission::InstanceLifecycle));
        assert!(Role::Operator.can(Permission::DownloadArtifact));
        assert!(!Role::Operator.can(Permission::InstanceAdmin));
        assert!(!Role::Operator.can(Permission::SupportAccess));
        assert!(!Role::Operator.can(Permission::AuditRead));
        assert!(!Role::Operator.can(Permission::ManageSessions));
        assert!(!Role::Operator.can(Permission::ManageNodeCredentials));

        assert!(Role::Support.can(Permission::Read));
        assert!(Role::Support.can(Permission::SupportAccess));
        assert!(!Role::Support.can(Permission::InstanceLifecycle));
        assert!(!Role::Support.can(Permission::DownloadArtifact));
        assert!(!Role::Support.can(Permission::InstanceAdmin));
        assert!(!Role::Support.can(Permission::AuditRead));
        assert!(!Role::Support.can(Permission::ManageSessions));
        assert!(!Role::Support.can(Permission::ManageNodeCredentials));

        assert!(Role::Viewer.can(Permission::Read));
        assert!(!Role::Viewer.can(Permission::InstanceLifecycle));
        assert!(!Role::Viewer.can(Permission::DownloadArtifact));
        assert!(!Role::Viewer.can(Permission::InstanceAdmin));
        assert!(!Role::Viewer.can(Permission::SupportAccess));
        assert!(!Role::Viewer.can(Permission::AuditRead));
        assert!(!Role::Viewer.can(Permission::ManageSessions));
        assert!(!Role::Viewer.can(Permission::ManageNodeCredentials));
    }

    #[test]
    fn role_and_audit_outcome_roundtrip() {
        for role in [Role::Owner, Role::Operator, Role::Support, Role::Viewer] {
            let parsed: Role = role.as_str().parse().expect("parse role");
            assert_eq!(parsed, role);
            assert_eq!(role.to_string(), role.as_str());
        }
        assert!("superadmin".parse::<Role>().is_err());

        for outcome in [
            AuditOutcome::Success,
            AuditOutcome::Failure,
            AuditOutcome::Denied,
            AuditOutcome::LockedOut,
        ] {
            let parsed: AuditOutcome = outcome.as_str().parse().expect("parse outcome");
            assert_eq!(parsed, outcome);
            assert_eq!(outcome.to_string(), outcome.as_str());
        }
        assert!("unknown".parse::<AuditOutcome>().is_err());
    }

    #[test]
    fn login_request_and_session_info_redact_secrets_in_debug() {
        let req = LoginRequest {
            username: "alice".to_owned(),
            password: "very-secret-password".to_owned(),
        };
        let req_dbg = format!("{req:?}");
        assert!(req_dbg.contains("alice"));
        assert!(!req_dbg.contains("very-secret-password"));
        assert!(req_dbg.contains("[REDACTED]"));

        let session = SessionInfo {
            session_id: Some("sid-1".to_owned()),
            user: "alice".to_owned(),
            role: Role::Operator,
            auth_method: AuthMethod::Session,
            csrf_token: Some("csrf-secret-value".to_owned()),
            created_at: Some(Utc::now()),
            expires_at: Some(Utc::now()),
            idle_expires_at: Some(Utc::now()),
        };
        let sess_dbg = format!("{session:?}");
        assert!(!sess_dbg.contains("csrf-secret-value"));
        assert!(sess_dbg.contains("[REDACTED]"));

        let issued = NodeCredentialIssuedResponse {
            credential: NodeCredentialSummary {
                id: "cred-1".to_owned(),
                node_id: uuid::Uuid::nil(),
                status: NodeCredentialStatus::Active,
                created_at: Utc::now(),
                rotated_at: None,
                revoked_at: None,
                last_used_at: None,
            },
            token: "bpa_super_secret_token".to_owned(),
        };
        let issued_dbg = format!("{issued:?}");
        assert!(issued_dbg.contains("cred-1"));
        assert!(!issued_dbg.contains("bpa_super_secret_token"));
        assert!(issued_dbg.contains("[REDACTED]"));

        for status in [NodeCredentialStatus::Active, NodeCredentialStatus::Revoked] {
            let parsed: NodeCredentialStatus = status.as_str().parse().expect("parse cred status");
            assert_eq!(parsed, status);
            assert_eq!(status.to_string(), status.as_str());
        }
        assert!("expired".parse::<NodeCredentialStatus>().is_err());
    }
}
