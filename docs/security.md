# Backplane Security Architecture (Phase 1a)

This document describes the authentication, session management, CSRF/Origin protection, RBAC, login rate limiting, HTTP security headers, and audit logging implemented in `backplane-control`.

## 1. Authentication model

Backplane supports two console/API authentication mechanisms and preserves the separate agent Bearer token contract:

1. **Admin Session Cookie (preferred for browser console and interactive API clients)**
   - Login via `POST /auth/login` with JSON `{ "username": "...", "password": "..." }`.
   - Sets an `HttpOnly` cookie `backplane_session` with:
     - `Path=/`
     - `HttpOnly`
     - `SameSite=Strict`
     - `Max-Age=43200` (12 hours)
     - `Secure` automatically enabled whenever the request arrives over HTTPS or behind a TLS-terminating proxy setting `X-Forwarded-Proto: https` (or RFC 7239 `Forwarded: proto=https`).
   - Session tokens are 256-bit OS-CSPRNG values. The `admin_sessions` SQLite table (migration `0005_security_auth_audit.sql`) stores **only the lowercase hex SHA-256 hash** (`token_hash`) and never the plaintext cookie token.
   - **Lifetimes:** 12-hour absolute TTL (`expires_at`) and 30-minute sliding idle timeout (`last_seen_at`, refreshed on every authenticated request).
   - **Rotation on login:** presenting an existing `backplane_session` cookie to `POST /auth/login` revokes the previous session and issues a fresh session ID, cookie token, and CSRF token.
   - **Logout and revocation:** `POST /auth/logout` revokes the active session and clears the cookie (`Max-Age=0`). Owners can revoke any session immediately via `POST /auth/sessions/{id}/revoke`.

2. **Legacy HTTP Basic Auth (automation & emergency fallback)**
   - Bootstrap owner credentials (`BACKPLANE_ADMIN_USER` / `BACKPLANE_ADMIN_PASSWORD`) always authenticate with the `owner` role.
   - Enabled by default (`BACKPLANE_ALLOW_BASIC_AUTH=true`) for automation, emergency access, and backwards compatibility; can be disabled by setting `BACKPLANE_ALLOW_BASIC_AUTH=false` so only session cookies are accepted.
   - Basic-authenticated machine clients are exempt from `X-CSRF-Token` and `Origin` checks.

3. **Node Agent Authentication (unchanged)**
   - `/api/v1/agents/*` continues to use constant-time `Authorization: Bearer <BACKPLANE_AGENT_TOKEN>`.

## 2. Users and RBAC roles

Additional users and roles can be provisioned via either:
- Environment configuration: `BACKPLANE_USERS` as a JSON array of `{"username","password","role"}` entries (validated fail-closed at startup; passwords redacted in `Debug` logs).
- SQLite `admin_users` table: stores salted PBKDF2-HMAC-SHA256 password hashes (`pbkdf2-sha256$<iterations>$<salt>$<dk>`), `role`, and a `disabled` flag.

### Role permission matrix

| Capability / Endpoints | `owner` | `operator` | `support` | `viewer` |
| --- | :---: | :---: | :---: | :---: |
| Read fleet, node metrics, job status, OpenAPI (`GET /api/v1/fleet`, `/api/v1/nodes/{id}/metrics`, `/api/v1/jobs/{id}`, `/api/v1/openapi.json`) | Yes | Yes | Yes | Yes |
| Lifecycle actions (`POST /api/v1/instances/{id}/actions` for `start`/`stop`/`restart`/`delete`; `POST /api/v1/instances/{id}/remove` for `delete`/`archive`/`export`) | Yes | Yes | No (`403`) | No (`403`) |
| Archive/export artifact download (`GET /api/v1/jobs/{id}/artifact`) | Yes | Yes | No (`403`) | No (`403`) |
| Privileged instance mutations (`POST /api/v1/instances`, `POST /api/v1/instances/{id}/update`, `PATCH /api/v1/instances/{id}/resources`, `POST /api/v1/instances/{id}/resources/apply`) | Yes | No (`403`) | No (`403`) | No (`403`) |
| Support operations (future terminal/screen/file; no endpoints yet) | Yes | No | Reserved | No |
| Audit log inspection (`GET /api/v1/audit`) | Yes | No (`403`) | No (`403`) | No (`403`) |
| Arbitrary session revocation (`POST /auth/sessions/{id}/revoke`) | Yes | No (`403`) | No (`403`) | No (`403`) |

Every permission denial returns `403 Forbidden` with `{"error":{"code":"forbidden",...}}` and records a `rbac.denied` audit event.

## 3. CSRF and Origin protection

- `POST /auth/login` and `GET /auth/session` return a `csrf_token` cryptographically bound to the raw session cookie via domain-separated SHA-256 (`backplane-csrf-v1:` prefix).
- Every state-changing request (`POST`, `PUT`, `PATCH`, `DELETE`) authenticated with the `backplane_session` cookie must:
  1. Supply a matching `X-CSRF-Token` header (verified in constant time); missing or mismatched tokens return `403 Forbidden` (`code: "csrf_invalid"`) and record `security.csrf_rejected`.
  2. When an `Origin` header is present, match the target scheme (`https` if HTTPS/`X-Forwarded-Proto: https`, else `http`) and `Host` (normalizing default ports `:80`/`:443`); `"null"`, malformed, or mismatched origins return `403 Forbidden` (`code: "origin_mismatch"`) and record `security.origin_rejected`.

## 4. Login rate limiting

`POST /auth/login` enforces an in-memory per-`(IP, username)` failure counter (`LoginRateLimiter`):
- 5 consecutive failed logins activate a 15-minute lockout window for that `(IP, username)` pair.
- Subsequent attempts during lockout (even with valid credentials) are rejected before password verification with `429 Too Many Requests`, a `Retry-After` header (seconds remaining), and a `locked_out` audit event.
- A successful login before reaching the threshold clears the failure counter for that `(IP, username)`.
- Tracked entries are bounded and pruned automatically to prevent unbounded memory growth.

## 5. HTTP security headers

All HTTP responses (API, `/auth/*`, embedded SPA, and error responses) receive:
- `X-Content-Type-Options: nosniff`
- `Referrer-Policy: no-referrer`
- `X-Frame-Options: DENY`
- `Content-Security-Policy` including `frame-ancestors 'none'` merged cleanly with the embedded SPA's hash-based `script-src` policy (without breaking SvelteKit's inline bootstrap script)
- `Permissions-Policy: accelerometer=(), camera=(), geolocation=(), gyroscope=(), magnetometer=(), microphone=(), payment=(), usb=()`
- `Cache-Control: no-store` on all `/api/*` and `/auth/*` routes
- `Strict-Transport-Security: max-age=31536000; includeSubDomains` whenever served over HTTPS or `X-Forwarded-Proto: https`

## 6. Audit logging

Migration `0005_security_auth_audit.sql` creates `audit_events` (`id, at, actor, role, action, target, outcome, ip, details_json`).

Recorded events include:
- Authentication: `auth.login` (`success`, `failure`, `locked_out`), `auth.logout`, `auth.session_revoke`
- Security denials: `rbac.denied`, `security.csrf_rejected`, `security.origin_rejected`
- Instance state changes: `instance.create`, `instance.start`, `instance.stop`, `instance.restart`, `instance.delete`, `instance.archive`, `instance.export`, `instance.update`, `instance.resources.update`, `instance.resources.apply`

Secrets (login passwords, session tokens, CSRF tokens, generated webapp passwords) are never written to audit records.

Owners query audit history via `GET /api/v1/audit` with optional `limit` (`1..=500`, default `50`), `offset`, `since` (RFC3339), `actor`, `action`, and `outcome` query parameters.
