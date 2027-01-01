# Backplane deployment (Phase 1)

This is the production deployment used for the Phase 1 read-only slice on `pangolin` (Linux). Phase 1 is **read-only** and uses pilot Basic auth for the console/API and a Bearer token for the node agent. Do not expose it without TLS + the configured auth, and replace pilot auth with OIDC/RBAC in Phase 3.

## Host prerequisites

- Linux x86_64/arm64, Rust toolchain, `pnpm`/Node for building the embedded UI.
- Rootless Podman with the user API socket enabled:

```bash
systemctl --user enable --now podman.socket
```

- A user with lingering enabled so user services survive logout/reboot.
- Port `8787` reachable only from trusted networks or a tunnel; `BACKPLANE_BIND=0.0.0.0:8787` is a LAN pilot setting. For hardened production behind Cloudflare Tunnel, switch to `BACKPLANE_BIND=127.0.0.1:8787` as described in [docs/security-hardening.md](security-hardening.md).

## Build

```bash
# Web: static SPA embedded into the Rust binary
pnpm --dir web install --frozen-lockfile
pnpm --dir web check
pnpm --dir web build
bash scripts/gen-sdk.sh

# Rust release binaries
cargo build --release -p backplane-control -p backplane-agent
```

The control-plane binary embeds `web/build` at compile time. Rebuild `backplane-control` after any web or CSP/static change.

## Layout on the host

```text
/home/somhairle/backplane/
  bin/backplane-control
  bin/backplane-agent
  backplane.env       # 0600, control-plane config (Basic admin + agent token)
  agent.env           # 0600, agent config (control URL + token + node identity)
  data/backplane.db   # SQLite (WAL)
  data/instances/     # Managed instance volumes (BACKPLANE_DATA_ROOT)
  data/archives/      # Export/archive ZIP artifacts (BACKPLANE_ARCHIVE_ROOT)
  logs/
```

## Environment

`backplane.env` (mode 0600):

```dotenv
BACKPLANE_BIND=0.0.0.0:8787
BACKPLANE_DATABASE_URL=sqlite:///home/somhairle/backplane/data/backplane.db
BACKPLANE_ADMIN_USER=admin
BACKPLANE_ADMIN_PASSWORD=<random>
BACKPLANE_AGENT_TOKEN=<random>
# Set to false after migrating all nodes to per-node HMAC credentials:
BACKPLANE_ALLOW_LEGACY_AGENT_TOKEN=true
BACKPLANE_ARCHIVE_ROOT=/home/somhairle/backplane/data/archives
```

`agent.env` (mode 0600):

```dotenv
BACKPLANE_CONTROL_URL=http://127.0.0.1:8787
# Preferred (Phase 2 per-node HMAC credential minted via POST /api/v1/nodes/{id}/credentials):
# BACKPLANE_AGENT_SECRET=<one-time per-node token>   # also accepts AGENT_SECRET
# Legacy shared Bearer fallback (used only when BACKPLANE_AGENT_SECRET / AGENT_SECRET is unset):
BACKPLANE_AGENT_TOKEN=<same token as control plane>
BACKPLANE_NODE_ID=<uuid>
BACKPLANE_NODE_NAME=pangolin
BACKPLANE_PODMAN_SOCKET=/run/user/1000/podman/podman.sock
BACKPLANE_DATA_ROOT=/home/somhairle/backplane/data/instances
BACKPLANE_ARCHIVE_ROOT=/home/somhairle/backplane/data/archives
BACKPLANE_INTERVAL_SECS=15
```

### Migrating a node to per-node HMAC credentials

1. As an `owner`, mint a per-node secret (returned **once**; only its SHA-256 hash is stored in SQLite):
   ```bash
   curl -fsS -X POST -u "$BACKPLANE_ADMIN_USER:$BACKPLANE_ADMIN_PASSWORD" \
     "http://127.0.0.1:8787/api/v1/nodes/${NODE_ID}/credentials"
   ```
2. Place the returned `token` into `agent.env` (`0600`) as `BACKPLANE_AGENT_SECRET=<token>` (or `AGENT_SECRET=<token>`), remove `BACKPLANE_AGENT_TOKEN`, and restart `backplane-agent.service`.
3. Verify the node stays `online` and `GET /api/v1/nodes/${NODE_ID}/credentials` shows `last_used_at` populated (without exposing any secret).
4. Once all nodes use per-node credentials, set `BACKPLANE_ALLOW_LEGACY_AGENT_TOKEN=false` in `backplane.env` and restart `backplane-control.service`. Rotate credentials anytime with `POST /api/v1/nodes/${NODE_ID}/credentials/rotate` or revoke immediately with `DELETE /api/v1/nodes/${NODE_ID}/credentials`.

In the single-node pilot, `backplane-control` and `backplane-agent` share `BACKPLANE_ARCHIVE_ROOT` on the local filesystem (defaulting to `<data_root>/../archives`). Multi-node artifact upload from remote agents is tracked as future work. Exported ZIP archives prefer executing a Python 3 `zipfile` script inside the running managed container so rootless subuid-owned files (including `.env` and other secrets/credentials) are captured completely; when the container is stopped or unavailable, the agent falls back to host-side ZIP creation and reports `partial: true` and `skipped_unreadable` in the job result if permission errors skip unreadable entries. Always protect archive storage and downloads accordingly.

Never commit these files or print secret values.

## Services

```bash
mkdir -p ~/.config/systemd/user
cp deploy/systemd/backplane-control.service deploy/systemd/backplane-agent.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now backplane-control.service backplane-agent.service
systemctl --user status backplane-control.service backplane-agent.service --no-pager
journalctl --user -u backplane-control.service -u backplane-agent.service -n 50 --no-pager
```

## Verification

With credentials supplied by the operator (do not print the password in logs):

```bash
# Health and fleet API (Basic auth for fleet; /healthz is public)
curl -fsS http://127.0.0.1:8787/healthz
curl -fsS -u "$BACKPLANE_ADMIN_USER:$BACKPLANE_ADMIN_PASSWORD" http://127.0.0.1:8787/api/v1/fleet

# Browser
# http://<host>:8787/              fleet dashboard
# http://<host>:8787/instances/<id>     read-only instance detail
```

The fleet should list the node `pangolin` as `online` and containers discovered through the rootless Podman socket. A node with no heartbeat for 30 seconds becomes `offline`.

## CSP and auth notes

- Static HTML responses receive a CSP whose `script-src` includes SHA-256 hashes of inline scripts extracted from the embedded `index.html` (SvelteKit's bootstrap). Rebuild `backplane-control` whenever `web/build` changes.
- Basic auth is a Phase 1 pilot gate for both console and API. Keep the service bound to loopback behind Cloudflare Tunnel with TLS, WAF, and Cloudflare Access on a dedicated admin hostname; never put Cloudflare Access in front of Hermes instance URLs.
- The control plane never proxies Hermes user chat traffic.

## Security hardening, audits & credential rotation

- **Operational hardening plan:** [docs/security-hardening.md](security-hardening.md) covers loopback-only binding, admin/agent hostname separation, Cloudflare Access/OIDC, WAF/rate limits, HSTS/TLS, SSH key-only access, firewall/fail2ban/auto-updates, per-node credential/mTLS migration, terminal/screen/file rules, alerting, and incident response.
- **Security acceptance checks:** [docs/security-acceptance.md](security-acceptance.md) provides concrete verification commands and expected outputs (`SEC-01` through `SEC-11`).
- **Cloudflare Tunnel ingress guide:** [deploy/cloudflared/README.md](../deploy/cloudflared/README.md) documents split admin/agent/instance ingress templates and Pangolin resolver notes (do not apply automatically).
- **Read-only host preflight audit:** run `bash scripts/security-preflight.sh` (optionally with `BACKPLANE_CHECK_URL=https://...`) to audit loopback bindings, Podman socket mounts, SSH/firewall posture, file permissions, `cloudflared`, TLS headers, and repository secret hygiene without printing secrets.
- **Credential rotation helper:** run `bash scripts/rotate-credentials.sh --all` (or `--admin` / `--agent`; requires `--force` to overwrite) to generate new `openssl` secrets into mode `0600` files under `~/.hermes/secrets/backplane-*`.

## Rollback

Stop the user services and restore the previous binary and database copy. SQLite migrations are additive; keep a copy of `data/backplane.db` before upgrades.

## Desktop runtime health and Bot Desktop notes

- The desktop image healthcheck is intentionally lightweight: it checks the Hermes webapp at `127.0.0.1:9120` and, for `profile=desktop`, that `Xvfb` is running. It does not run `hermes computer-use doctor` every 30 seconds.
- `entrypoint.sh` makes `/tmp/hermes-runtime` writable by the container's `hermes` user so Hermes Bot Desktop can create `hermes-bot-desktop-alloc.lock`. Keep this ownership when rebuilding the desktop image.
- `cua-driver` is baked into the image under `/opt/hermes-cua-tools` and seeded into `/opt/data/tools` at startup; the runtime bind mount would otherwise hide the build-time install.
- The Backplane API (`POST /api/v1/instances`) and console both default new instances to the `desktop` profile when `profile` is omitted; `headless` remains selectable explicitly, and legacy specs/heartbeats without a profile continue to deserialize as `headless`.
- Webapp auto-provisioning on create (`provision_webapp` defaults to `true`): the control plane generates a strong random password and returns `webapp: { username, password, url }` once in the initial `201 Created` response (never persisted in job results, specs, or logs, and omitted on idempotent replays). The agent configures `webapp.enabled`, `webapp.host`, `webapp.port`, optional `webapp.public_url`, and sets the password over stdin via Podman exec (`hermes webapp password --username <user> --password-stdin`), rolling back the container if provisioning fails.
- Version and runtime metadata: container/image inspect populates `image_digest`, `image_created_at`, and label-based `version`; if no version label exists, the agent runs `hermes --version` once during `create`/`start`/`update` and caches the version while the image/digest remain unchanged. `desktop_status.computer_use_ready` remains `false` unless explicitly reported by the runtime.
- Live vs spec-only resource updates: use `POST /api/v1/instances/{id}/resources/apply` to apply `memory_bytes`, `cpus`, and `pids_limit` live via Podman's update API (revision bumps only on success). Live `/dev/shm` (`shm_bytes`) changes are unsupported by Podman and fail explicitly; to change `shm_bytes`, persist the new limit with spec-only `PATCH /api/v1/instances/{id}/resources` and recreate the container via `POST /api/v1/instances/{id}/update`.
- On Pangolin, cloudflared uses a wrapper at `/home/somhairle/bin/cloudflared` that pins `TUNNEL_DNS_RESOLVER_ADDRS=192.168.3.1:53` before executing `cloudflared.real`. Preserve this wrapper when upgrading cloudflared, or move the flag into a root-managed systemd drop-in; see [deploy/cloudflared/README.md](../deploy/cloudflared/README.md).
