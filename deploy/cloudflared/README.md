# Cloudflare Tunnel & Access Guide for Backplane

Reference configuration and operational guidance for exposing Backplane behind `cloudflared` on `pangolin` (Linux).

> **Manual review required — do not apply automatically.**
> These examples use placeholder hostnames (`example.com`) and tunnel identifiers (`<TUNNEL_UUID>`). Always substitute real values outside Git, validate ingress rules with `cloudflared tunnel ingress validate`, and reload manually during a planned maintenance window.

---

## 1. Hostname & Ingress Separation

Keep the three Backplane traffic planes on separate hostnames so edge policies never conflict:

1. **Admin console & API (`admin.backplane.example.com`)**:
   - Protected by **Cloudflare Access (OIDC + MFA)** and WAF.
   - Proxies to `http://127.0.0.1:8787` (`backplane-control` bound strictly to loopback).
   - Edge WAF blocks `/api/v1/agents/*` on this hostname.
2. **Node agent control plane (`agent.backplane.example.com`)**:
   - Used only by remote node agents (on `pangolin`, the local agent connects directly to `http://127.0.0.1:8787` and does not need to traverse Cloudflare).
   - **No interactive browser Access login** (which would break automated heartbeats). Use **Cloudflare Access Service Tokens** or **Cloudflare mTLS** plus strict path filtering.
   - Ingress allows **only** `/api/v1/agents/heartbeat`, `/api/v1/agents/jobs/<id>/result`, and `/healthz`; all other paths return `http_status:404`.
3. **Hermes user instances (`<instance>.example.com`)**:
   - Each managed Hermes instance routes directly to its isolated local gateway port (`http://127.0.0.1:<instance-port>` -> container `:9120`).
   - **Never put Cloudflare Access in front of Hermes instance URLs.** Cloudflare Access breaks official Hermes Desktop/mobile client probing and WebSocket upgrades; rely on each Hermes instance's built-in webapp login gate.

---

## 2. Example `cloudflared` `config.yml`

Store the active tunnel config outside Git (for example `/etc/cloudflared/config.yml`, owned by `root`, mode `0640`, with credentials JSON at mode `0600`).

```yaml
tunnel: <TUNNEL_UUID>
credentials-file: /etc/cloudflared/<TUNNEL_UUID>.json

ingress:
  # --- Admin plane: console + admin API (behind Cloudflare Access + WAF) ---
  - hostname: admin.backplane.example.com
    service: http://127.0.0.1:8787
    originRequest:
      connectTimeout: 10s
      noHappyEyeballs: false
      httpHostHeader: admin.backplane.example.com

  # --- Agent plane: strictly scoped to agent ingestion and liveness ---
  - hostname: agent.backplane.example.com
    path: ^/api/v1/agents/(heartbeat|jobs/[A-Za-z0-9_-]+/result)$
    service: http://127.0.0.1:8787
    originRequest:
      connectTimeout: 10s
      httpHostHeader: agent.backplane.example.com

  - hostname: agent.backplane.example.com
    path: ^/healthz$
    service: http://127.0.0.1:8787
    originRequest:
      connectTimeout: 5s
      httpHostHeader: agent.backplane.example.com

  # Fail closed for any non-agent path on the agent hostname
  - hostname: agent.backplane.example.com
    service: http_status:404

  # --- Hermes user instances (NO Cloudflare Access; Hermes built-in login only) ---
  - hostname: hermes-demo.example.com
    service: http://127.0.0.1:19120
    originRequest:
      connectTimeout: 10s

  # --- Mandatory default catch-all ---
  - service: http_status:404
```

### Dry-run validation (before reloading `cloudflared`)

```bash
# Validate YAML syntax and ingress rule ordering
cloudflared tunnel ingress validate --config /etc/cloudflared/config.yml

# Verify exact route matching for each hostname/path
cloudflared tunnel ingress rule https://admin.backplane.example.com/
cloudflared tunnel ingress rule https://agent.backplane.example.com/api/v1/agents/heartbeat
cloudflared tunnel ingress rule https://agent.backplane.example.com/api/v1/fleet
# Expected: /api/v1/fleet on agent hostname matches http_status:404
```

---

## 3. Pangolin Wrapper & DNS Resolver Pinning

On `pangolin`, `cloudflared` runs through a wrapper script at `/home/somhairle/bin/cloudflared` that pins the local LAN DNS resolver before exec'ing `cloudflared.real`:

```sh
#!/bin/sh
export TUNNEL_DNS_RESOLVER_ADDRS=192.168.3.1:53
exec /home/somhairle/bin/cloudflared.real "$@"
```

**Operational requirements:**

- **Preserve `TUNNEL_DNS_RESOLVER_ADDRS=192.168.3.1:53`** whenever upgrading `cloudflared`. Replacing `/home/somhairle/bin/cloudflared` directly with the upstream binary drops this pin and can break tunnel DNS resolution on Pangolin's network.
- When upgrading `cloudflared`, replace `cloudflared.real` (and keep the wrapper executable), **or** migrate the environment pin into a root-managed systemd drop-in:
  ```ini
  # /etc/systemd/system/cloudflared.service.d/10-resolver.conf
  [Service]
  Environment=TUNNEL_DNS_RESOLVER_ADDRS=192.168.3.1:53
  ```
  Run `sudo systemctl daemon-reload` and verify with `systemctl show -p Environment cloudflared` before removing the wrapper.
- Verify the wrapper remains intact with `bash scripts/security-preflight.sh`.

---

## 4. Cloudflare Access, WAF & Rate Limit Recommendations

Configure these controls in the Cloudflare Dashboard / Zero Trust console (see [docs/security-hardening.md](../../docs/security-hardening.md) for JSON policy templates and full incident runbooks):

### Cloudflare Access

- **`admin.backplane.example.com`:**
  - Create a Self-Hosted Access Application covering the entire hostname.
  - Allow only authorized operators via organization OIDC / SSO group claims (e.g., `backplane-admins`) with **MFA required**.
  - Set short session TTL (`4h`–`8h`), `HttpOnly` + `Secure` + `SameSite=Lax`, and enable session IP binding.
- **`agent.backplane.example.com`:**
  - Do **not** attach an interactive IdP login policy.
  - For remote nodes, use either a Cloudflare Access **Service Auth** policy (dedicated Service Token per node) or **Cloudflare mTLS** client certificate verification.
- **`<instance>.example.com` (Hermes instances):**
  - Do **not** attach Cloudflare Access; verify no wildcard Access app (`*.example.com`) accidentally matches instance hostnames.

### WAF & Cache Rules

1. **Block agent API on admin host:** Block `http.host eq "admin.backplane.example.com" and starts_with(http.request.uri.path, "/api/v1/agents/")`.
2. **Allowlist methods/paths on agent host:** Block any request to `agent.backplane.example.com` that is not `POST /api/v1/agents/heartbeat`, `POST /api/v1/agents/jobs/<id>/result`, or `GET /healthz`.
3. **Require `application/json` on mutating API calls:** Block `POST`/`PATCH`/`PUT` to `/api/*` lacking `Content-Type: application/json`.
4. **Enable Cloudflare Managed Ruleset + OWASP Core Ruleset.**
5. **Bypass edge cache** for both `admin.backplane.example.com` and `agent.backplane.example.com`.

### Rate Limiting

- **Admin auth / `401` bursts:** 10 req / 1 min per IP -> Block 15 min.
- **Admin mutating API calls (`POST`/`PATCH`/`DELETE` `/api/*`):** 30 req / 1 min per IP -> Block 5 min.
- **Archive artifact downloads (`/api/v1/jobs/*/artifact`):** 5 req / 5 min per IP -> Block 15 min.
- **Agent heartbeats (`/api/v1/agents/heartbeat`):** 30 req / 1 min per IP (adjust if multiple agents share one NAT egress IP) -> Block 2 min.

### TLS & HSTS

- SSL/TLS mode: **Full (Strict)**; Minimum TLS **1.2**; **TLS 1.3** enabled; **0-RTT disabled** on admin and agent hosts.
- Enable **Always Use HTTPS** and **Automatic HTTPS Rewrites**.
- Enable **HSTS** (`max-age=31536000; includeSubDomains`) once HTTPS is verified on all subdomains.

---

## 5. Related References

- [Security hardening plan](../../docs/security-hardening.md)
- [Security acceptance checklist](../../docs/security-acceptance.md)
- [Deployment guide](../../docs/deployment.md)
- [Host preflight audit script](../../scripts/security-preflight.sh)
