# Backplane Security Hardening Plan (Phase 1b — Infrastructure & Operations)

This document defines the operational security architecture and hardening plan for running Backplane on `pangolin` (Linux) behind Cloudflare Tunnel. It covers network boundaries, edge access control, host hardening, credential lifecycle, container/runtime isolation, monitoring, and incident response.

> **Scope and current baseline:** The current codebase implements pilot HTTP Basic authentication for the console/admin API (`require_console_basic` / `require_admin_basic`), a shared Bearer token (`BACKPLANE_AGENT_TOKEN`) for node agents (`require_agent_bearer`), constant-time comparisons, SHA-256 hash-based CSP, `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`, `Cache-Control: no-store` on `/api/*`, and canonicalized archive path validation (`resolve_artifact_path`). This plan hardens the surrounding host and Cloudflare edge immediately (Phase 1b) and establishes the migration path to session/OIDC, RBAC, and per-node mTLS credentials.

---

## 1. Security Architecture & Trust Boundaries

Backplane separates three distinct traffic planes. Never collapse them onto a single hostname or Cloudflare Access policy:

| Plane | Example Hostname | Origin Target | Edge Gate | App Auth | Notes |
| --- | --- | --- | --- | --- | --- |
| **Admin console & API** | `admin.backplane.example.com` | `http://127.0.0.1:8787` | Cloudflare Access (OIDC + MFA) + WAF + Rate Limit | Pilot Basic -> Phase 1a/3 Session/OIDC + RBAC + CSRF | Block `/api/v1/agents/*` at edge on this host |
| **Node agent control plane** | `agent.backplane.example.com` | `http://127.0.0.1:8787` | WAF path allowlist + Access Service Token or mTLS + Rate Limit | Pilot Bearer -> Per-node token/HMAC -> mTLS | Allow **only** `/api/v1/agents/*` and `GET /healthz`; all other paths return `404` |
| **Hermes user instances** | `<instance>.example.com` | `http://127.0.0.1:<instance-port>` | **No Cloudflare Access**; WAF/TLS only | Hermes built-in webapp login gate | Never put Cloudflare Access in front of Hermes Webapp; it breaks Desktop/mobile probing and WebSocket upgrades |

**Core invariants:**

1. **Control plane never proxies user chat traffic.** User traffic terminates at each Hermes instance gateway (`:9120` inside its isolated container).
2. **One container = one tenant boundary = one owner.** Managed instances are strictly gated by `backplane.managed=true` and `backplane.instance-id=<id>`. Unmanaged containers remain read-only.
3. **Origin is loopback-only.** `backplane-control` binds to `127.0.0.1:8787` so no LAN or WAN peer can bypass Cloudflare TLS, WAF, or Access.
4. **No arbitrary shell execution.** `backplane-agent` communicates with rootless Podman exclusively over the Unix socket REST API using structured arguments (`argv` arrays).

---

## 2. Hostname Separation & Cloudflare Tunnel Ingress

Separate the admin UI/API and agent ingestion onto distinct hostnames so interactive browser authentication (Cloudflare Access OIDC) never blocks automated node heartbeats, and agent endpoints cannot serve the admin console.

See [deploy/cloudflared/README.md](../deploy/cloudflared/README.md) for full ingress configuration details and Pangolin DNS wrapper instructions.

### Recommended `config.yml` (reference only — do not auto-apply)

```yaml
tunnel: <TUNNEL_UUID>
credentials-file: /etc/cloudflared/<TUNNEL_UUID>.json

ingress:
  # 1. Admin console and admin API (protected by Cloudflare Access + WAF)
  - hostname: admin.backplane.example.com
    service: http://127.0.0.1:8787
    originRequest:
      noTLSVerify: false
      connectTimeout: 10s
      httpHostHeader: admin.backplane.example.com

  # 2. Agent heartbeat and job result endpoints ONLY (no interactive Access login)
  - hostname: agent.backplane.example.com
    path: ^/api/v1/agents/(heartbeat|jobs/[^/]+/result)$
    service: http://127.0.0.1:8787
    originRequest:
      connectTimeout: 10s
      httpHostHeader: agent.backplane.example.com

  - hostname: agent.backplane.example.com
    path: ^/healthz$
    service: http://127.0.0.1:8787
    originRequest:
      connectTimeout: 5s

  # Reject all non-agent paths on the agent hostname
  - hostname: agent.backplane.example.com
    service: http_status:404

  # 3. Hermes instances (example — NEVER gated by Cloudflare Access)
  - hostname: hermes-demo.example.com
    service: http://127.0.0.1:19120
    originRequest:
      connectTimeout: 10s

  # 4. Mandatory fail-closed catch-all
  - service: http_status:404
```

**Pangolin wrapper requirement:** Pangolin uses `/home/somhairle/bin/cloudflared` to pin `TUNNEL_DNS_RESOLVER_ADDRS=192.168.3.1:53` before executing `cloudflared.real`. Preserve this wrapper during upgrades or migrate the variable to a root-managed systemd drop-in before removing the wrapper.

---

## 3. Cloudflare Access (OIDC / Zero Trust) for Admin Plane

Protect `admin.backplane.example.com` with a Cloudflare Access Self-Hosted Application backed by your identity provider (Feishu OIDC, Google Workspace, Okta, or GitHub Org SSO).

### Admin Access Application Settings

- **Application domain:** `admin.backplane.example.com` (all paths)
- **Session duration:** `8h` (or `4h` for high-sensitivity operations); enable **Instant Auth** only with hardware-backed or IdP-enforced MFA.
- **Identity providers:** Organization OIDC / SSO only (disable one-time PIN fallback once OIDC is verified, or restrict OTP to explicit break-glass admin emails).
- **Cookie settings:** `HttpOnly`, `Secure`, `SameSite=Lax` (or `Strict` if no cross-site deep links are needed); enable **Binding cookie** to reduce session cookie replay across IPs.
- **CORS:** Keep disabled (Backplane console is strictly same-origin).

### Example Admin Access Policy (Logical Specification)

```json
{
  "name": "Backplane Admins (OIDC + MFA)",
  "decision": "allow",
  "include": [
    {
      "oidc": {
        "identity_provider_id": "<IDP_UUID>",
        "claim_name": "groups",
        "claim_value": "backplane-admins"
      }
    }
  ],
  "require": [
    {
      "auth_method": {
        "auth_method": "mfa"
      }
    },
    {
      "email_domain": {
        "domain": "example.com"
      }
    }
  ],
  "exclude": []
}
```

### Example Agent Access Policy (Service Token — Optional Defense in Depth)

For remote nodes connecting over the internet to `agent.backplane.example.com`, either:

1. Create a separate Access Application on `agent.backplane.example.com` with a **Service Auth** policy allowing only dedicated Cloudflare Access Service Tokens (`CF-Access-Client-Id` / `CF-Access-Client-Secret`), **or**
2. Enforce **Cloudflare mTLS** client certificates on `agent.backplane.example.com` (see Section 9).

```json
{
  "name": "Backplane Node Agents (Service Token)",
  "decision": "non_identity",
  "include": [
    {
      "service_token": {
        "token_id": "<NODE_SERVICE_TOKEN_UUID>"
      }
    }
  ]
}
```

> **Single-node local agent note:** On `pangolin`, `backplane-agent` talks directly to `http://127.0.0.1:8787` over loopback and does not traverse Cloudflare Tunnel. Only remote nodes need `https://agent.backplane.example.com`.

> **Critical reminder:** Never attach a Cloudflare Access application to `*.example.com` wildcard or to individual Hermes instance hostnames (`<instance>.example.com`).

---

## 4. Cloudflare WAF, Rate Limits, TLS & HSTS

### TLS & Transport Security (Zone / Hostname Rules)

- **SSL/TLS encryption mode:** `Full (Strict)` for the zone (Cloudflare Tunnel terminates TLS at Cloudflare's edge and authenticates the tunnel via origin credentials).
- **Minimum TLS version:** `TLS 1.2` (enable `TLS 1.3` and `0-RTT` **off** for `admin.*` and `agent.*` to prevent replay of early-data `POST` requests).
- **Always Use HTTPS:** Enabled.
- **Automatic HTTPS Rewrites:** Enabled.
- **HSTS:** Configure once HTTPS is confirmed across all subdomains:
  - `Strict-Transport-Security: max-age=31536000; includeSubDomains`
  - Only enable `preload` after confirming no internal/legacy HTTP-only subdomains exist under the parent zone.
- **Origin headers (already emitted by `backplane-control`):**
  - `X-Content-Type-Options: nosniff`
  - `X-Frame-Options: DENY`
  - `Referrer-Policy: no-referrer`
  - `Content-Security-Policy`: `default-src 'self'; script-src 'self' 'sha256-...'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'`
  - `Cache-Control: no-store` on all `/api/*` routes and `401` Basic challenges.

### WAF Custom Rules

Apply rules in order on the Backplane zone:

1. **Block agent API on admin host:**
   - Expression: `(http.host eq "admin.backplane.example.com" and starts_with(http.request.uri.path, "/api/v1/agents/"))`
   - Action: `Block`
2. **Restrict agent host to exact agent paths & methods:**
   - Expression: `(http.host eq "agent.backplane.example.com" and not ((http.request.method eq "POST" and (http.request.uri.path eq "/api/v1/agents/heartbeat" or http.request.uri.path matches "^/api/v1/agents/jobs/[A-Za-z0-9_-]+/result$")) or (http.request.method eq "GET" and http.request.uri.path eq "/healthz")))`
   - Action: `Block`
3. **Require JSON content-type on mutating API calls:**
   - Expression: `(http.host in {"admin.backplane.example.com" "agent.backplane.example.com"} and http.request.method in {"POST" "PATCH" "PUT"} and starts_with(http.request.uri.path, "/api/") and not starts_with(http.request.headers["content-type"][0], "application/json"))`
   - Action: `Block`
4. **Managed Rules:** Enable Cloudflare Managed Ruleset and OWASP Core Ruleset (monitor in `Log` mode briefly if false positives appear on JSON payloads, then enforce `Block`).
5. **Disable caching on admin & agent hosts:** Add a Cache Rule matching `http.host in {"admin.backplane.example.com" "agent.backplane.example.com"}` -> `Bypass cache` (prevents accidental edge caching of authenticated HTML or artifacts).

### Rate Limiting Rules

| Target | Expression | Threshold | Mitigation |
| --- | --- | --- | --- |
| **Admin auth / login brute force** | `http.host eq "admin.backplane.example.com"` and (`http.request.uri.path eq "/api/v1/auth/login"` or response `401`) | 10 requests / 1 minute per IP | Block for 15 minutes |
| **Admin API mutations** | `http.host eq "admin.backplane.example.com"` and `http.request.method in {"POST" "PATCH" "DELETE"}` and `starts_with(http.request.uri.path, "/api/")` | 30 requests / 1 minute per IP | Block for 5 minutes |
| **Archive artifact downloads** | `http.host eq "admin.backplane.example.com"` and `http.request.uri.path matches "^/api/v1/jobs/[^/]+/artifact$"` | 5 requests / 5 minutes per IP | Block for 15 minutes |
| **Agent heartbeats** | `http.host eq "agent.backplane.example.com"` and `http.request.uri.path eq "/api/v1/agents/heartbeat"` | 30 requests / 1 minute per IP (tune for multi-node NAT) | Block for 2 minutes |

---

## 5. Origin Loopback Binding & Filesystem Isolation

### Bind `backplane-control` to Loopback Only

In the Phase 1 LAN pilot, `deploy/backplane.env.example` used `BACKPLANE_BIND=0.0.0.0:8787`. For hardened production behind Cloudflare Tunnel, restrict the control plane strictly to loopback:

```dotenv
# /home/somhairle/backplane/backplane.env (mode 0600)
BACKPLANE_BIND=127.0.0.1:8787
```

Verify after restarting `backplane-control.service`:

```bash
ss -tlnp 'sport = :8787'
# Expected: Local Address:Port shows 127.0.0.1:8787 only (never 0.0.0.0:8787 or [::]:8787)
```

### Filesystem Permissions & Directory Hygiene

Enforce least-privilege permissions on all host directories and secret files:

| Path | Recommended Mode | Owner | Rationale |
| --- | --- | --- | --- |
| `/home/somhairle/backplane/backplane.env` | `0600` | `somhairle` | Contains admin password and agent token |
| `/home/somhairle/backplane/agent.env` | `0600` | `somhairle` | Contains agent token |
| `~/.hermes/secrets/` | `0700` | `somhairle` | Staged rotated secrets directory |
| `~/.hermes/secrets/backplane-*` | `0600` | `somhairle` | Rotated credential files generated by helper |
| `/home/somhairle/backplane/data/` | `0700` | `somhairle` | SQLite database (`backplane.db`, `-wal`, `-shm`) |
| `/home/somhairle/backplane/data/backplane.db` | `0600` | `somhairle` | Inventory, jobs, revisions |
| `/home/somhairle/backplane/data/archives/` | `0700` | `somhairle` | Exported ZIP archives (contain instance `.env` / secrets) |
| `/home/somhairle/backplane/data/instances/` | `0700` | `somhairle` | Per-instance rootless Podman data volumes |

### systemd Unit Hardening (User Units)

The shipped user units already set `NoNewPrivileges=true` and `PrivateTmp=true`. Keep `EnvironmentFile=` pointing strictly to `0600` files outside Git. Avoid passing secrets as CLI flags (CLI arguments are visible in `/proc/<pid>/cmdline` to processes running under the same UID or without `hidepid=2`).

---

## 6. Host Hardening: SSH, Firewall, Fail2ban & Auto-Updates

### 6.1 SSH Key-Only Configuration

Create a drop-in `/etc/ssh/sshd_config.d/10-backplane-hardening.conf` (root-owned, `0644`):

```sshdconfig
PermitRootLogin no
PasswordAuthentication no
KbdInteractiveAuthentication no
ChallengeResponseAuthentication no
PubkeyAuthentication yes
AuthenticationMethods publickey
PermitEmptyPasswords no
MaxAuthTries 3
LoginGraceTime 30
X11Forwarding no
AllowAgentForwarding no
AllowTcpForwarding local
ClientAliveInterval 300
ClientAliveCountMax 2
AllowUsers somhairle
```

**Safe rollout procedure (prevent SSH lockout):**

1. Verify your Ed25519 SSH public key is in `~/.ssh/authorized_keys` (`0600`) and test a **new** key-only login in a second terminal.
2. Validate config syntax: `sudo sshd -t` and verify effective settings: `sudo sshd -T | grep -E 'passwordauthentication|permitrootlogin|kbdinteractiveauthentication'`.
3. Reload SSH while keeping your current session open: `sudo systemctl reload ssh` (or `sshd`).
4. Confirm a fresh key login succeeds and password login is refused before closing the existing session.

### 6.2 Host Firewall (UFW / nftables)

Default-deny all inbound traffic; permit SSH only from trusted management CIDRs (LAN/VPN/Tailscale). Never expose port `8787` or Hermes container ports directly to WAN.

**UFW baseline example:**

```bash
sudo ufw default deny incoming
sudo ufw default allow outgoing
# Restrict SSH to trusted management subnet(s)
sudo ufw allow from 192.168.3.0/24 to any port 22 proto tcp comment 'SSH from trusted LAN'
# Explicitly deny direct Backplane origin port from non-loopback
sudo ufw deny 8787/tcp comment 'Backplane loopback-only'
sudo ufw enable
sudo ufw status verbose
```

**Notes on rootless Podman & cloudflared:**
- `cloudflared` uses outbound TCP `443` and UDP `7844` (QUIC) / TCP `7844` (HTTP/2 fallback) plus DNS to `192.168.3.1:53`. Outbound default-allow satisfies this; if restricting egress later, explicitly allow those destinations.
- Rootless Podman uses user-mode networking (`pasta` / `slirp4netns`) and binds published ports on the host namespace; bind managed Hermes gateway ports to `127.0.0.1:<port>` whenever routed via Cloudflare Tunnel so LAN hosts cannot reach container gateways directly.

### 6.3 Fail2ban

Install and configure `/etc/fail2ban/jail.d/backplane-sshd.local`:

```ini
[sshd]
enabled = true
backend = systemd
port = ssh
maxretry = 5
findtime = 10m
bantime = 1h
bantime.increment = true
bantime.maxtime = 24h
```

Enable and verify:

```bash
sudo systemctl enable --now fail2ban
sudo fail2ban-client status sshd
```

### 6.4 Automatic Security Updates

On Debian/Ubuntu hosts (`pangolin`):

```bash
sudo apt-get update && sudo apt-get install -y unattended-upgrades apt-listchanges needrestart
sudo dpkg-reconfigure -plow unattended-upgrades
```

In `/etc/apt/apt.conf.d/50unattended-upgrades`:
- Enable security origins (`"${distro_id}:${distro_codename}-security"`).
- Enable `Unattended-Upgrade::Remove-Unused-Dependencies "true";`.
- Set `Unattended-Upgrade::Automatic-Reboot "false";` if unattended restarts of Hermes containers are unacceptable; monitor `/var/run/reboot-required` and schedule controlled weekly reboots.
- Track `podman`, `cloudflared`, and kernel updates weekly; rebuild `backplane-control` / `backplane-agent` when Rust security advisories (`cargo audit`) affect dependencies.

---

## 7. Secret Management & Credential Rotation

### Storage Convention

- Never store secrets in Git, `docs/`, `deploy/*.example`, shell history, or container images.
- Staged rotated credentials generated by `scripts/rotate-credentials.sh` are stored in `~/.hermes/secrets/` (`0700`) as `0600` files:
  - `~/.hermes/secrets/backplane-admin-password`
  - `~/.hermes/secrets/backplane-agent-token`

### Rotation Cadence

| Credential | Maximum Age | Trigger for Immediate Rotation |
| --- | --- | --- |
| `BACKPLANE_ADMIN_PASSWORD` | 90 days (or retired once OIDC-only) | Operator offboarding, suspected leak, failed login anomaly |
| `BACKPLANE_AGENT_TOKEN` | 90 days | Node decommission, host compromise, suspected leak |
| Cloudflare Tunnel credentials JSON | 180–365 days | Host migration or compromise |
| Cloudflare Access Service Tokens | 90–180 days | Node decommission or compromise |
| Per-instance Hermes webapp password | Owner-managed | On incident or owner request |

### Rotation Procedure (Using `scripts/rotate-credentials.sh`)

1. **Generate new credentials** (never prints old or new values; refuses to overwrite existing files without `--force`):
   ```bash
   bash scripts/rotate-credentials.sh --all
   # To replace previously staged files intentionally:
   bash scripts/rotate-credentials.sh --all --force
   ```
2. **Apply to `/home/somhairle/backplane/backplane.env` and `agent.env` (`0600`):**
   - Back up the current `.env` files with `0600` permissions in a restricted directory during the maintenance window.
   - Update `BACKPLANE_ADMIN_PASSWORD` in `backplane.env` and `BACKPLANE_AGENT_TOKEN` in both `backplane.env` and `agent.env` using a local editor or non-echoing script (never pass secrets via `echo` on a shared terminal or log them).
   - For multi-node deployments, stage the new token on remote agents before restarting `backplane-control` (or use dual-token overlap once Phase 2 per-node tokens are active).
3. **Restart services cleanly:**
   ```bash
   systemctl --user restart backplane-control.service backplane-agent.service
   systemctl --user status backplane-control.service backplane-agent.service --no-pager
   ```
4. **Verify without printing secrets:**
   - Confirm `GET http://127.0.0.1:8787/healthz` returns `{"ok":true}`.
   - Confirm old credentials return `401 Unauthorized` and new credentials return `200 OK` on `/api/v1/fleet`.
   - Confirm `pangolin` heartbeat refreshes within 15–30 seconds (`status: online`).
5. **Clean up:** Store the new admin credential in the team password vault, then securely remove any temporary backup `.env` copies (`shred -u` or `rm -f` on SSD/CoW filesystems).

---

## 8. Migration Path: Shared Agent Token -> Per-Node Credentials & mTLS

The Phase 1 pilot uses a single shared `BACKPLANE_AGENT_TOKEN` across all agents. While acceptable for a single-node loopback pilot on `pangolin`, multi-node deployments MUST migrate off a shared token to eliminate lateral movement and cross-node spoofing.

### Phase A — Per-Node Scoped Tokens + Replay Protection (Phase 1a / Phase 2)

1. **Database schema (`node_credentials` table):** Store `(credential_id, node_id, token_hash_argon2_or_sha256, status [active|rotating|revoked], created_at, expires_at, last_used_at)` — never store plaintext tokens in SQLite.
2. **Strict `node_id` binding:** Middleware resolves the Bearer token to an authenticated `auth_node_id` and rejects any `POST /api/v1/agents/heartbeat` or `POST /api/v1/agents/jobs/{job_id}/result` where payload `node_id != auth_node_id` (`403 Forbidden`).
3. **Timestamp + nonce replay protection:** Require `X-Backplane-Timestamp` (RFC3339/Unix epoch, ±60s skew window) and `X-Backplane-Nonce` (UUIDv4 cached in SQLite/memory for ≥120s) signed with HMAC-SHA256 over `METHOD\nPATH\nTIMESTAMP\nNONCE\nSHA256(BODY)`. Reject expired timestamps or replayed nonces with `401`/`409`.
4. **Dual-token zero-downtime rotation:** Allow up to two `active` credentials per `node_id` during rotation windows; revoke the old credential once the agent heartbeats with the new one.

### Phase B — Per-Node Enrollment & mTLS (Phase 3)

1. **Private CA:** Provision a dedicated internal Backplane Agent CA (offline root + online intermediate, Ed25519 or ECDSA P-256).
2. **One-time bootstrap enrollment:** Admin generates a short-lived (15 min), single-use enrollment token bound to a target `node_name`. The node agent generates its keypair locally (private key never leaves the node, mode `0600`), submits a CSR, and receives a leaf client certificate with `CN=<node_id>` and `SAN=URI:urn:backplane:node:<node_id>` (30–90 day lifetime).
3. **mTLS termination:**
   - **Option 1 (Cloudflare mTLS):** Upload the Backplane Agent CA to Cloudflare SSL/TLS -> Client Certificates / Custom Hostname mTLS, enforce `cf.tls_client_auth.cert_verified` on `agent.backplane.example.com`, and forward verified certificate identity headers (never trust client-supplied copies; strip/overwrite at edge).
   - **Option 2 (Origin mTLS / WireGuard):** Terminate mTLS directly in `backplane-control` (via `rustls` client verifier) on a private mesh (Tailscale/WireGuard) or TCP tunnel.
4. **Revocation & renewal:** Agents automatically renew certificates at 70% lifetime; compromised nodes are immediately revoked via SQLite revocation list (`cert_serial` / `fingerprint_sha256`) checked on every request.

---

## 9. Terminal, Screen, File & Container Security Rules

These rules govern both existing Phase 2/3 runtime operations (`exec`, `export`, `archive`, Bot Desktop) and upcoming interactive terminal/screen/file capabilities:

### Container & Podman Isolation

- **No Podman/Docker socket inside containers:** Managed containers must NEVER mount `/run/user/*/podman/podman.sock`, `/run/podman/podman.sock`, or `/var/run/docker.sock`.
- **Rootless Podman only:** Run containers under the unprivileged rootless Podman user namespace; do not enable `--privileged`, `CAP_SYS_ADMIN`, `--pid=host`, or `--network=host`.
- **Resource limits enforced:** Set `memory_bytes`, `cpus`, `shm_bytes`, and `pids_limit` on all managed containers to contain fork bombs and memory exhaustion.
- **Managed label guard:** Mutations and exec calls are strictly restricted to containers carrying both `backplane.managed=true` and the expected `backplane.instance-id=<id>`.

### Interactive Terminal / Exec Security Rules

- **Argv-only execution:** Never construct shell strings (`sh -c "..."`) from user input. Use structured `ExecSpec { cmd: Vec<String>, user, stdin }`.
- **Short-lived, single-use scoped tokens:** When WebSocket terminal/log streaming is enabled, mint opaque tokens with `TTL <= 60s`, bound to `(operator_id, instance_id, action, session_id)`. Redeem once on upgrade, reject expired or reused tokens (`401` / WS close `4401`), and never embed long-lived credentials in query strings or access logs.
- **Idle and absolute session timeouts:** Terminate idle terminal sessions after 15 minutes and enforce a maximum session duration (e.g., 4 hours).
- **Explicit intervention policy:** Per the product spec, admin/main-agent intervention into user instances defaults to `never` (`never | read_only | act`) and requires explicit audit logging of actor, instance, timestamp, and command/session ID.

### Bot Screen / Desktop Security Rules

- **No direct public VNC/X11 exposure:** `Xvfb` and desktop tooling stay strictly inside the container namespace; never publish raw VNC/X11 ports (`5900+`, `6000+`) to `0.0.0.0`.
- **Authenticated gateway only:** Screen viewing or computer-use interaction goes through the authenticated Hermes instance webapp (`127.0.0.1:9120` via its isolated tunnel) or authenticated Backplane control proxy with short-lived session tokens.
- **Least-privilege runtime directory:** Keep `/tmp/hermes-runtime` scoped inside the container (`hermes` user) rather than bind-mounting host `/tmp`.

### File Access & Archive Artifact Security Rules

- **Strict root confinement:** Every file/archive path must be absolute, free of `..` and NUL bytes, non-symlink (`symlink_metadata`), regular file, and canonicalized strictly beneath `BACKPLANE_ARCHIVE_ROOT` (enforced by `resolve_artifact_path`).
- **Sanitized download headers:** Sanitize `Content-Disposition` filenames (`[A-Za-z0-9._-]`, `.zip` suffix) and always set `X-Content-Type-Options: nosniff` and `Cache-Control: no-store`.
- **Archive sensitivity & TTL:** Because `export_instance` and `archive_instance` capture container `/opt/data` (including `.env` and credentials), treat every ZIP artifact as high-sensitivity secret material:
  - Enforce a short download/retention TTL (target: **24 hours** default, max **72 hours**), rejecting expired downloads (`410 Gone` / `404 Not Found`) and pruning expired files on a timer.
  - Record an audit entry for every archive creation and download (`actor`, `job_id`, `instance_id`, `bytes`, `timestamp`, `source_ip`).
  - Encrypt archive storage at rest (full-disk encryption on host; envelope encryption in Phase 3).

---

## 10. Audit Events & Alerting Matrix

Retain control-plane and agent journals (`journalctl --user`) plus Cloudflare Access/WAF logs for at least **90 days** (ship off-host to append-only log storage when multi-node).

| Event Category | Specific Signal | Severity | Alert Condition |
| --- | --- | --- | --- |
| **Admin authentication** | Repeated `401` on `admin.backplane.*` or Cloudflare Access deny | High | ≥5 failures in 5m from any IP or account |
| **Login lockout / WAF** | Rate-limit trigger (`429`) or account lockout (`423`) | High | Any lockout event or ≥2 WAF blocks in 5m |
| **Agent auth & spoofing** | Invalid Bearer token (`401`), cross-node job result (`409`/`403`), replay rejection | Critical | Any single cross-node or replay event; ≥3 invalid tokens in 5m |
| **Lifecycle mutations** | `create_instance`, `remove` (`delete`/`archive`/`export`), `update_instance`, `resources` | Medium (Audit) | Log every call; alert on bulk deletes (>3 in 10m) |
| **Archive downloads** | `GET /api/v1/jobs/{id}/artifact` (`serving job archive artifact`) | High | Alert on every download in pilot; verify actor matches ticket |
| **Unmanaged guard hits** | `409 instance_unmanaged` mutation attempts | Medium | ≥2 attempts in 10m (possible misconfiguration or probing) |
| **Host listener drift** | `backplane-control` bound to `0.0.0.0` or unexpected open port | Critical | Any non-loopback bind detected by `scripts/security-preflight.sh` |
| **Container boundary** | Running container mounting `podman.sock` or `docker.sock` | Critical | Immediate alert on any match |
| **Host SSH / Fail2ban** | SSH login outside allowed hours/IPs; fail2ban ban spike | High | Any successful root login (should be impossible); >10 bans/hr |
| **Availability / tunnel** | Node marked `offline` (>30s no heartbeat) or `cloudflared` disconnected | High | Node offline >2m or tunnel down >1m |
| **Credential expiry** | Secret/cert age >75 days (of 90d rotation window) | Medium | Weekly reminder until rotated |

---

## 11. Incident Response Runbook

### General Principles

- **Contain first, preserve evidence, never print secrets into tickets or chat.**
- Capture volatile evidence before destructive remediation (`systemctl --user status`, `journalctl --user --since "-2h"`, `ss -tlnp`, `podman ps -a`, `podman inspect` metadata without env secrets, Cloudflare Audit/Access logs).

### Scenario A: Suspected Admin Credential or Session Compromise

1. **Immediate edge block (≤2 min):** In Cloudflare Zero Trust -> Access -> Users, **Revoke active sessions** for the affected user and disable/remove the user from the `Backplane Admins` policy. If broad compromise is suspected, temporarily switch the `admin.backplane.example.com` Access policy to `Block` (or break-glass admin only).
2. **Rotate admin credential:** Run `bash scripts/rotate-credentials.sh --admin --force`, apply to `/home/somhairle/backplane/backplane.env`, and restart `backplane-control.service`.
3. **Audit actions:** Query SQLite `jobs` and `instance_revisions` plus `journalctl --user -u backplane-control.service` for any unauthorized `create_instance`, `update_instance`, `remove`, or `/artifact` downloads during the exposure window.
4. **If an archive was downloaded:** Treat every secret inside the exported instance's `.env` as compromised and rotate all API keys/webapp passwords for that instance.

### Scenario B: Suspected Agent Token Compromise or Rogue Node

1. **Isolate ingestion (≤2 min):** If remote agents use Cloudflare Tunnel, temporarily block `agent.backplane.example.com` in Cloudflare WAF or revoke the node's Access Service Token / client certificate.
2. **Inspect fleet & jobs:** Check `GET /api/v1/fleet` and SQLite `nodes`/`jobs` for unknown `node_id`s, unexpected heartbeats, or forged job results.
3. **Rotate agent token:** Run `bash scripts/rotate-credentials.sh --agent --force`, update `backplane.env` and trusted `agent.env` files, and restart `backplane-control.service` and `backplane-agent.service`.
4. **Verify:** Confirm rogue requests now receive `401 Unauthorized` and only legitimate nodes report `online`.

### Scenario C: Suspected Container Escape or Host Compromise (`pangolin`)

1. **Disconnect ingress:** Stop `cloudflared` (`sudo systemctl stop cloudflared`) and stop `backplane-control.service` / `backplane-agent.service` to sever remote command channels.
2. **Preserve forensic snapshot:** Do not wipe disks immediately. Record running processes (`ps auxf`), sockets (`ss -tunap`), `lastlog`/`journalctl`, and `podman ps -a` output to an off-host forensic volume.
3. **Freeze workloads:** Stop affected Hermes containers (`podman stop <name>`) and inspect host mounts and cron/systemd user units (`~/.config/systemd/user/`, `/etc/cron*`, `~/.ssh/authorized_keys`).
4. **Rebuild & rotate everything:** Provision a clean host OS, restore verified database/instance backups predating compromise, and rotate **all** credentials: SSH keys, Cloudflare Tunnel token, `BACKPLANE_ADMIN_PASSWORD`, `BACKPLANE_AGENT_TOKEN`, and all Hermes instance `.env` API keys/passwords.

### Scenario D: Accidental Secret Exposure in Git, Logs, or Archives

1. **Assume immediate compromise** if a secret touched a remote Git repository, public log, or untrusted host.
2. **Rotate immediately** using `scripts/rotate-credentials.sh` (or provider console for Cloudflare/LLM keys) **before** cleaning Git history.
3. **Purge artifacts:** Delete exposed archive ZIPs from `BACKPLANE_ARCHIVE_ROOT`, remove untracked secret files from workspaces, and scrub Git history if committed (`git filter-repo` + force-push with team coordination).
4. **Verify clean state:** Re-run `bash scripts/security-preflight.sh` and confirm zero secret scan findings.

---

## 12. Related Documents & Scripts

- [Security acceptance checklist](security-acceptance.md) — concrete verification commands and expected outputs.
- [Cloudflare Tunnel & Access deployment guide](../deploy/cloudflared/README.md) — split ingress templates and Pangolin DNS wrapper notes.
- [Deployment guide](deployment.md) — host layout, systemd units, and rollback.
- [Host preflight audit script](../scripts/security-preflight.sh) — read-only host and repository security check.
- [Credential rotation helper](../scripts/rotate-credentials.sh) — `openssl`-based `0600` credential generator.
