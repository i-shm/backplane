# Backplane Security Acceptance Checklist

Concrete, repeatable verification procedures and expected outputs for validating Backplane infrastructure and application security controls prior to production exposure or release sign-off.

> **Safety rules while executing checks:**
> - Never paste production passwords or tokens directly onto a shared terminal without `HISTCONTROL=ignorespace` or reading from `0600` files (`~/.hermes/secrets/backplane-*`).
> - Never log or attach raw `Authorization`, `Cookie`, or `Set-Cookie` headers to tickets or PRs.
> - Run destructive or lockout tests against a staging instance or with an allowlisted test IP so you do not lock yourself out of production.

## Environment variables used in examples

```bash
export ORIGIN_URL="http://127.0.0.1:8787"
export ADMIN_URL="https://admin.backplane.example.com"
export AGENT_URL="https://agent.backplane.example.com"
# Load test credentials from 0600 files (never echo them):
export TEST_ADMIN_USER="admin"
export TEST_ADMIN_PASS="$(cat ~/.hermes/secrets/backplane-admin-password)"
export TEST_AGENT_TOKEN="$(cat ~/.hermes/secrets/backplane-agent-token)"
```

---

## Acceptance Summary Matrix

| ID | Control Area | Enforcement Layer | Current Baseline vs. Target Gate | Status |
| --- | --- | --- | --- | --- |
| `SEC-01` | Unauthenticated access blocked | App + Edge | Enforced now (`require_console_basic` + Cloudflare Access) | `[ ]` |
| `SEC-02` | Login lockout & brute-force rate limit | Edge WAF + App (Phase 1a/3) | Edge rate limit now; app lockout gate on session auth | `[ ]` |
| `SEC-03` | CSRF protection on state-changing routes | App (Phase 1a/3) + Cookie attrs | Required when cookie/session auth is enabled | `[ ]` |
| `SEC-04` | RBAC / least-privilege authorization | App (Phase 1a/3) + Edge Access | Admin-only gate now; multi-role checks on RBAC rollout | `[ ]` |
| `SEC-05` | Agent replay & cross-node rejection | App + Edge | Cross-node job result `409` now; nonce/node-bound token gate | `[ ]` |
| `SEC-06` | Terminal / exec token expiry & scoping | App (Phase 2+ terminal) | Required before enabling WebSocket terminal/screen | `[ ]` |
| `SEC-07` | Path traversal & symlink confinement | App (`auth.rs`, `jobs.rs`, `static_assets.rs`) | Enforced now (`401` / `400 invalid_artifact_path` / `404`) | `[ ]` |
| `SEC-08` | Container cannot access Podman socket | Host + Podman runtime | Enforced now (rootless Podman, zero socket mounts) | `[ ]` |
| `SEC-09` | Archive download TTL & audit trail | App + Host ops | Audit log + `no-store` now; TTL enforcement (`410`/`404`) gate | `[ ]` |
| `SEC-10` | HTTP security headers & TLS/HSTS | App + Cloudflare Edge | Origin headers now; HSTS/TLS 1.2+ at Cloudflare edge | `[ ]` |
| `SEC-11` | Secret scan & file permission hygiene | Repo + Host (`security-preflight.sh`) | Enforced now via `scripts/security-preflight.sh` | `[ ]` |

---

## SEC-01: Unauthenticated Access

Verify that only `GET /healthz` is public, while the embedded SPA, static assets, admin API, unknown `/api/*` paths, and agent endpoints reject unauthenticated requests.

### Commands

```bash
# 1. Public liveness probe (exact GET /healthz)
curl -sS -w "\nHTTP %{http_code}\n" "${ORIGIN_URL}/healthz"

# 2. Non-GET /healthz must NOT bypass auth
curl -sS -o /dev/null -w "POST /healthz -> %{http_code}\n" -X POST "${ORIGIN_URL}/healthz"

# 3. Console root, SPA deep link, admin API, OpenAPI, and unknown /api/* without credentials
for path in "/" "/instances/test-id" "/api/v1/fleet" "/api/v1/openapi.json" "/api/v1/does-not-exist"; do
  code="$(curl -sS -o /dev/null -w "%{http_code}" "${ORIGIN_URL}${path}")"
  echo "GET ${path} -> ${code}"
done

# 4. Agent endpoints without Bearer token
curl -sS -o /dev/null -w "POST /api/v1/agents/heartbeat -> %{http_code}\n" \
  -X POST -H "Content-Type: application/json" -d '{}' "${ORIGIN_URL}/api/v1/agents/heartbeat"

curl -sS -o /dev/null -w "POST /api/v1/agents/jobs/job-1/result -> %{http_code}\n" \
  -X POST -H "Content-Type: application/json" -d '{}' "${ORIGIN_URL}/api/v1/agents/jobs/job-1/result"

# 5. Edge hostname separation check (if Cloudflare Tunnel + Access are live)
curl -sSI "${ADMIN_URL}/" | grep -iE '^(http/|location:)'
curl -sS -o /dev/null -w "AGENT_URL / -> %{http_code}\n" "${AGENT_URL}/"
curl -sS -o /dev/null -w "AGENT_URL /api/v1/fleet -> %{http_code}\n" "${AGENT_URL}/api/v1/fleet"
```

### Expected outputs

- `GET /healthz` -> `{"ok":true}` and `HTTP 200`.
- `POST /healthz` -> `401`.
- Every unauthenticated request to `/`, `/instances/test-id`, `/api/v1/fleet`, `/api/v1/openapi.json`, `/api/v1/does-not-exist` -> `401` with `WWW-Authenticate: Basic realm="Backplane"` and `Cache-Control: no-store`.
- Unauthenticated `POST /api/v1/agents/heartbeat` and `POST /api/v1/agents/jobs/job-1/result` -> `401` with `WWW-Authenticate: Bearer realm="Backplane"`.
- On Cloudflare edge: `GET ${ADMIN_URL}/` redirects (`302`) to `https://<team>.cloudflareaccess.com/...` (or returns `401`/`403`); `GET ${AGENT_URL}/` and `GET ${AGENT_URL}/api/v1/fleet` return `403` (WAF block) or `404` (ingress catch-all).

---

## SEC-02: Login Lockout & Brute-Force Rate Limiting

Verify that repeated failed authentication attempts are throttled/locked out at the edge (Cloudflare WAF rate limit) and, once app-level session login is enabled, locked out by the control plane.

### Commands

```bash
# Edge / Basic brute-force check (run from an isolated test IP against ADMIN_URL)
for i in $(seq 1 12); do
  code="$(curl -sS -o /dev/null -w "%{http_code}" -u "admin:wrong-password-${i}" "${ADMIN_URL}/api/v1/fleet")"
  echo "attempt ${i}: HTTP ${code}"
done

# App-level session login lockout check (Phase 1a/3 when POST /api/v1/auth/login exists)
for i in $(seq 1 6); do
  code="$(curl -sS -o /dev/null -w "%{http_code}" -X POST \
    -H "Content-Type: application/json" \
    -d '{"username":"admin","password":"invalid-test-only"}' \
    "${ORIGIN_URL}/api/v1/auth/login")"
  echo "login attempt ${i}: HTTP ${code}"
done
```

### Expected outputs

- **Edge WAF rate limit:** Initial attempts return `401` (or Access `302`/`403`), and once the threshold (e.g., 10 requests / 1 minute) is exceeded, subsequent requests return `429 Too Many Requests` (or `403` per rule mitigation) with a Cloudflare rate-limit response.
- **App session login lockout (Phase 1a/3 gate):** Attempts 1–5 return `401 Unauthorized`; attempt 6+ returns `429 Too Many Requests` or `423 Locked` with `Retry-After` header, and a valid credential for that locked account is still rejected until the cooldown expires.
- Audit log records failed login attempts and the lockout event **without** logging the submitted password.

---

## SEC-03: CSRF Protection

Verify that cross-origin state-changing requests cannot execute actions using a browser's ambient session cookie. (Applicable once cookie-based session/OIDC authentication is enabled; also verify origin checks.)

### Commands

```bash
# 1. Cross-origin POST with forged Origin and missing CSRF token (using a valid session cookie jar)
curl -sS -i -b /tmp/bp-test-cookies.txt \
  -X POST \
  -H "Origin: https://evil.example.net" \
  -H "Content-Type: application/json" \
  -d '{"action":"restart"}' \
  "${ORIGIN_URL}/api/v1/instances/test-node:hermes-demo/actions"

# 2. Same-origin POST with session cookie but missing/invalid X-CSRF-Token header
curl -sS -i -b /tmp/bp-test-cookies.txt \
  -X POST \
  -H "Origin: ${ADMIN_URL}" \
  -H "X-CSRF-Token: invalid-token" \
  -H "Content-Type: application/json" \
  -d '{"action":"restart"}' \
  "${ORIGIN_URL}/api/v1/instances/test-node:hermes-demo/actions"

# 3. Inspect Set-Cookie flags on login response (mask token value)
curl -sSI "${ADMIN_URL}/" | grep -i '^set-cookie:' | sed -E 's/=([^;]+)/=[REDACTED]/g'
```

### Expected outputs

- Cross-origin `POST`/`PATCH`/`DELETE` with mismatched `Origin` or missing/invalid CSRF token -> `403 Forbidden` (JSON `ApiErrorBody`, no job enqueued).
- Session cookies carry `HttpOnly`, `Secure`, and `SameSite=Lax` (or `SameSite=Strict`).
- Cross-origin `Content-Type: text/plain` or `application/x-www-form-urlencoded` mutation requests are rejected with `403` / `415` (and blocked by Cloudflare WAF rule 3).

---

## SEC-04: RBAC & Least-Privilege Authorization

Verify that unprivileged or non-owner identities cannot invoke admin mutations, view other tenants' instances, or download archive artifacts.

### Commands

```bash
# 1. Non-admin / viewer token attempting a mutation (Phase 1a/3 RBAC gate)
curl -sS -o /dev/null -w "viewer POST /api/v1/instances -> %{http_code}\n" \
  -X POST -H "Authorization: Bearer ${VIEWER_SESSION_OR_TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{"node_id":"00000000-0000-0000-0000-000000000001","name":"unauth-test","image":"hermes:latest"}' \
  "${ORIGIN_URL}/api/v1/instances"

# 2. Non-admin attempting archive download
curl -sS -o /dev/null -w "viewer GET artifact -> %{http_code}\n" \
  -H "Authorization: Bearer ${VIEWER_SESSION_OR_TOKEN}" \
  "${ORIGIN_URL}/api/v1/jobs/${SAMPLE_ARCHIVE_JOB_ID}/artifact"

# 3. Unmanaged container mutation guard (enforced in current pilot!)
curl -sS -w "\nHTTP %{http_code}\n" \
  -u "${TEST_ADMIN_USER}:${TEST_ADMIN_PASS}" \
  -X POST -H "Content-Type: application/json" \
  -d '{"action":"restart"}' \
  "${ORIGIN_URL}/api/v1/instances/${UNMANAGED_INSTANCE_ID}/actions"
```

### Expected outputs

- Non-admin / viewer attempting `POST /api/v1/instances`, `/actions`, `/remove`, `/update`, `PATCH /resources`, or `GET /jobs/{id}/artifact` -> `403 Forbidden`.
- Member attempting to inspect or mutate another member's instance -> `403 Forbidden` (or `404 Not Found` to avoid ID enumeration).
- Even for a valid admin, attempting to mutate an unmanaged container (e.g. `hermes-dai` lacking `backplane.managed=true`) -> `409 Conflict` with error code `instance_unmanaged`.

---

## SEC-05: Agent Replay & Cross-Node Rejection

Verify that an agent cannot report results for another node's job, replay an already-completed job result, or replay stale signed requests.

### Commands

```bash
# 1. Cross-node job result attempt (enforced now in complete_job)
# Supply a valid running job_id belonging to node A, but send node_id = node B
curl -sS -w "\nHTTP %{http_code}\n" \
  -X POST \
  -H "Authorization: Bearer ${TEST_AGENT_TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{"node_id":"99999999-9999-9999-9999-999999999999","status":"succeeded","result":{}}' \
  "${ORIGIN_URL}/api/v1/agents/jobs/${RUNNING_JOB_ID}/result"

# 2. Replay of an already-completed terminal job result (enforced now)
curl -sS -w "\nHTTP %{http_code}\n" \
  -X POST \
  -H "Authorization: Bearer ${TEST_AGENT_TOKEN}" \
  -H "Content-Type: application/json" \
  -d "{\"node_id\":\"${REAL_NODE_ID}\",\"status\":\"succeeded\",\"result\":{}}" \
  "${ORIGIN_URL}/api/v1/agents/jobs/${SUCCEEDED_JOB_ID}/result"

# 3. Signed timestamp/nonce replay test (Phase 1a/2 replay protection gate)
# Send identical X-Backplane-Timestamp + X-Backplane-Nonce + X-Backplane-Signature twice:
# Request 1 -> 202 Accepted; Request 2 (exact replay) -> 401/409 Rejected
# Request 3 with timestamp older than 60s -> 401 Unauthorized

# 4. Per-node credential mismatch test (Phase 1a/2 per-node token / Phase 3 mTLS gate)
# Send Node A's credential with payload node_id = Node B -> 403 Forbidden
```

### Expected outputs

- Cross-node `POST /api/v1/agents/jobs/{job_id}/result` -> `409 Conflict` (`ApiErrorBody`), job remains owned by the original node.
- Replayed terminal job result -> `409 Conflict`, state unchanged.
- Replayed nonce or stale timestamp (`|now - ts| > 60s`) -> `401 Unauthorized` or `409 Conflict` (once replay headers are enforced).
- Per-node token or mTLS certificate `CN` mismatch against heartbeat `node_id` -> `403 Forbidden` (never overwrites another node's inventory).

---

## SEC-06: Terminal Token Expiry & Scoping

Applicable when interactive container terminal/log WebSocket streaming is enabled (Phase 2+).

### Commands

```bash
# 1. Mint a short-lived terminal token for instance A (admin auth)
#    Expected: 200/201 with expires_at <= now + 60s; token is single-use and scoped to instance A.

# 2. Attempt to redeem instance A's token against instance B's WebSocket endpoint
#    Expected: HTTP 401/403 or WebSocket close 4401/1008.

# 3. Wait >60s (past TTL), then attempt WebSocket upgrade with the expired token
#    Expected: HTTP 401 Unauthorized (or WS close 4401).

# 4. Redeem a fresh valid token once (succeeds), then immediately attempt to reuse the same token
#    Expected: second upgrade rejected with HTTP 401 Unauthorized (single-use enforcement).

# 5. Verify access logs / journal do NOT contain the raw terminal token
journalctl --user -u backplane-control.service --since "-5m" --no-pager | grep -F "${SAMPLE_TERM_TOKEN_PREFIX}" || echo "PASS: token not logged"
```

### Expected outputs

- Expired, cross-instance, or reused terminal tokens are rejected (`401`/`403` or WS close `4401`/`1008`).
- Raw terminal tokens never appear in `journalctl` output or reverse-proxy logs.

---

## SEC-07: Path Traversal & Symlink Confinement

Verify that path traversal cannot bypass console authentication, escape embedded static assets, or read arbitrary host files via job artifact download.

### Commands

```bash
# 1. Auth exemption traversal test (must NOT match /api/v1/agents/ exemption)
curl -sS --path-as-is -o /dev/null -w "GET /api/v1/agents/../fleet -> %{http_code}\n" \
  "${ORIGIN_URL}/api/v1/agents/../fleet"

# 2. Embedded static asset traversal test (with valid admin Basic auth)
curl -sS --path-as-is -u "${TEST_ADMIN_USER}:${TEST_ADMIN_PASS}" \
  -o /dev/null -w "GET /../../etc/passwd -> %{http_code}\n" \
  "${ORIGIN_URL}/../../etc/passwd"

# 3. Automated unit tests for artifact path confinement, symlink rejection, and filename sanitization
cargo test -p backplane-control resolve_artifact_path
cargo test -p backplane-control sanitize_download_filename
cargo test -p backplane-control console_auth_exemptions
```

### Expected outputs

- `GET /api/v1/agents/../fleet` (unauthenticated) -> `401 Unauthorized`.
- `GET /../../etc/passwd` -> `404` (or SPA fallback HTML with zero `/etc/passwd` content; verify body never contains `root:x:0:0`).
- All three Rust unit test groups pass:
  - `resolve_artifact_path_allows_valid_file_and_rejects_escapes` -> `ok` (rejects empty, relative, `..`, outside root, directory, missing file with `400 invalid_artifact_path` / `404`).
  - `resolve_artifact_path_rejects_symlink_inside_archive_root` -> `ok` (symlinks rejected even inside `BACKPLANE_ARCHIVE_ROOT`).
  - `sanitize_download_filename_prevents_header_and_path_injection` -> `ok` (CRLF/quote/path chars stripped or replaced with safe `.zip` fallback).

---

## SEC-08: Container Cannot Access Podman Socket

Verify that no running container has the host Podman or Docker socket mounted, and that a managed Hermes container cannot reach the host runtime API.

### Commands

```bash
# 1. Host-side inspection across ALL running containers
podman ps -q | xargs -r podman inspect --format '{{.Name}}: {{range .Mounts}}{{.Source}}->{{.Destination}} {{end}}' \
  | grep -Ei '(podman\.sock|docker\.sock|/run/user/[0-9]+/podman|/run/podman)' \
  && echo "FAIL: runtime socket mounted!" || echo "PASS: no runtime socket mounts found"

# 2. In-container verification against a running managed container
podman exec "${MANAGED_CONTAINER_NAME}" sh -c \
  'ls -la /run/podman/podman.sock /var/run/docker.sock /run/user/*/podman/podman.sock 2>&1 || true'

# 3. Verify rootless non-privileged flags on managed containers
podman inspect --format '{{.Name}} privileged={{.HostConfig.Privileged}} pidMode={{.HostConfig.PidMode}} netMode={{.HostConfig.NetworkMode}}' \
  "${MANAGED_CONTAINER_NAME}"
```

### Expected outputs

- Host-side mount scan prints `PASS: no runtime socket mounts found`.
- Inside the managed container, all socket paths report `No such file or directory`.
- `privileged=false`, `pidMode=` (not `host`), and `netMode=` (not `host`).

---

## SEC-09: Archive Download TTL & Audit Logging

Verify that archive downloads enforce authentication, no-cache headers, safe attachment headers, structured audit logs, and retention TTL expiration.

### Commands

```bash
# 1. Inspect headers on a valid archive download (do not write body to terminal)
curl -sS -D - -o /dev/null \
  -u "${TEST_ADMIN_USER}:${TEST_ADMIN_PASS}" \
  "${ORIGIN_URL}/api/v1/jobs/${SUCCEEDED_ARCHIVE_JOB_ID}/artifact"

# 2. Confirm audit log entry emitted (no secret payload logged)
journalctl --user -u backplane-control.service --since "-5m" --no-pager \
  | grep "serving job archive artifact"

# 3. Verify non-archive job cannot be downloaded as artifact
curl -sS -w "\nHTTP %{http_code}\n" \
  -u "${TEST_ADMIN_USER}:${TEST_ADMIN_PASS}" \
  "${ORIGIN_URL}/api/v1/jobs/${CREATE_OR_ACTION_JOB_ID}/artifact"

# 4. Expired archive TTL test (once TTL cleanup/enforcement is enabled)
# Attempt download of an archive older than configured TTL (e.g. >24h):
# Expected: HTTP 410 Gone or 404 Not Found, and ZIP file removed from BACKPLANE_ARCHIVE_ROOT.
```

### Expected outputs

- Valid download returns `HTTP 200`, `Content-Type: application/zip`, `Content-Disposition: attachment; filename="<sanitized>.zip"`, `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`.
- Journal contains structured line `serving job archive artifact` with `job_id`, `kind`, `archive_path`, `bytes`.
- Non-archive job ID returns `400 Bad Request` (`invalid_job_kind`).
- Expired archive returns `410 Gone` or `404 Not Found` and no stale ZIP remains on disk past retention window.

---

## SEC-10: Security Headers & TLS / HSTS Checks

Verify baseline security headers at both origin and Cloudflare edge.

### Commands

```bash
# 1. Origin headers on /healthz and authenticated /api/v1/fleet
curl -sSI "${ORIGIN_URL}/healthz"
curl -sSI -u "${TEST_ADMIN_USER}:${TEST_ADMIN_PASS}" "${ORIGIN_URL}/api/v1/fleet"

# 2. Live HTTPS edge check (via preflight helper)
BACKPLANE_CHECK_URL="${ADMIN_URL}/healthz" bash scripts/security-preflight.sh

# 3. Direct TLS + HSTS inspection on admin and agent hostnames
curl -sSI --proto '=https' --tlsv1.2 "${ADMIN_URL}/" | grep -iE '^(http/|strict-transport-security:|x-content-type-options:|x-frame-options:|referrer-policy:|content-security-policy:|cache-control:)'
curl -sSI --proto '=https' --tlsv1.2 "${AGENT_URL}/healthz" | grep -iE '^(http/|strict-transport-security:|x-content-type-options:|x-frame-options:|referrer-policy:|content-security-policy:|cache-control:)'
```

### Expected outputs

- Origin responses include:
  - `x-content-type-options: nosniff`
  - `referrer-policy: no-referrer`
  - `x-frame-options: DENY`
  - `content-security-policy: default-src 'self'; script-src 'self' 'sha256-...'; ... frame-ancestors 'none'; base-uri 'self'` (no `'unsafe-inline'` or `'unsafe-eval'` in `script-src`)
  - `cache-control: no-store` on all `/api/*` routes
- Edge HTTPS responses additionally include:
  - TLS 1.2 or TLS 1.3 handshake (`--tlsv1.2` succeeds; plaintext HTTP redirects `301`/`308` to HTTPS)
  - `strict-transport-security: max-age=31536000; includeSubDomains` (or stronger)

---

## SEC-11: Secret Scan, Host Preflight & Redaction Tests

Verify no plaintext tokens exist in the repository, host directories and `.env` files are non-world-readable, ports are loopback-only, and Rust `Debug` implementations redact secrets.

### Commands

```bash
# 1. Run read-only host & repository security preflight
BACKPLANE_CHECK_URL="${ADMIN_URL}/healthz" bash scripts/security-preflight.sh

# 2. Verify no .env or private key files are tracked in Git
git ls-files | grep -Ei '(^|/)\.env($|\.)|\.(pem|key|p12)$|backplane\.env$|agent\.env$' \
  && echo "FAIL: secret file tracked in Git!" || echo "PASS: no secret files tracked"

# 3. Verify Rust config Debug redaction unit tests pass
cargo test -p backplane-control loads_defaults_and_required_auth
cargo test -p backplane-agent validates_config_and_redacts_token_in_debug
```

### Expected outputs

- `scripts/security-preflight.sh` completes with `FAIL=0` (every check prints only `[PASS]`, `[WARN]`, or `[FAIL]` and never prints any secret value).
- `git ls-files` check prints `PASS: no secret files tracked`.
- Both Rust redaction tests pass (`[REDACTED]` present, secret strings absent from `Debug` output).
