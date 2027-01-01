# Backplane

Backplane is a self-hosted control plane for Hermes Agent fleets. It pairs a single Rust control-plane binary with one Rust node agent per host and an embedded SvelteKit console. The product manages isolated Hermes containers, host capacity, and per-instance endpoints while keeping each instance on its own container and volume boundary.

## At a glance

- **Current phase:** Phase 3 slice (instance profiles, runtime metadata, image updates with rollback, resource limit specs, and Phase 3 web console dialogs/runtime views) layered on top of Phase 1 and Phase 2a.
- **Control plane:** Rust (Axum + Tokio + SQLx/SQLite), with an OpenAPI 3.1 contract generated from Rust types; durable jobs drive managed instance actions.
- **Node agent:** Rust agent using the Podman REST API over a Unix socket; no shell command construction.
- **Console:** Svelte 5 + SvelteKit static SPA embedded in the control-plane binary; no Node runtime in production.
- **API client:** Rust -> `utoipa` OpenAPI -> `@hey-api/openapi-ts` TypeScript SDK and TanStack Query options.
- **UI layer:** `shadcn-svelte` (Mira / Neutral / Radius 0) with all 62 official components vendored and tracked in `docs/ui/component-usage.md`; supports English and Simplified Chinese (`en` / `zh-CN`).
- **Platform model:** all OS-specific code lives in `crates/backplane-platform`; Linux and macOS are Tier 1, Windows and FreeBSD are Tier 2.

## Status and scope

Phase 2a adds a safe lifecycle slice on top of the read-only Phase 1 foundation: declarative managed instance creation and start/stop/restart/delete through durable jobs.

**Implemented**

- Node agent heartbeat, idempotent node/instance inventory, and stale-node detection (30 seconds).
- Durable `jobs` and `instance_revisions` tables (migration `0002_lifecycle_jobs.sql`) plus runtime metadata columns (`profile`, `version`, `image_digest`, `image_created_at`, `desktop_status_json` in migration `0003_phase3_runtime_metadata.sql`); jobs are claimed atomically in the heartbeat acknowledgement and reported back through `POST /api/v1/agents/jobs/{job_id}/result`.
- Managed lifecycle API: `POST /api/v1/instances` (defaults new instances to `profile: desktop` while keeping `headless` selectable and preserving `headless` for legacy specs/heartbeats; supports optional `public_url`, `webapp_username`, `provision_webapp` [default `true`], `pids_limit`, advisory `disk_bytes`, and profile-suggested defaults with explicit values remaining authoritative), `POST /api/v1/instances/{id}/actions`, `POST /api/v1/instances/{id}/remove` (`delete` / `archive` / `export` with optional `delete_data`), `POST /api/v1/instances/{id}/update` (durable `update_instance` job with stop/rename backup, recreate on same data volume, readiness verification, and automatic rollback on failure), `PATCH /api/v1/instances/{id}/resources` (spec-only: persists updated limits into a new spec revision; applies on next container recreate/update), `POST /api/v1/instances/{id}/resources/apply` (live apply: enqueues `update_resources` job via Podman container update API for memory/CPU/PIDs; updates spec revision only on success), `GET /api/v1/jobs/{id}`, and `GET /api/v1/jobs/{id}/artifact` (ZIP download for succeeded `archive`/`export` jobs); managed instances are labeled `backplane.managed=true`, `backplane.instance-id=<id>`, `backplane.profile=<profile>`, and `backplane.url=<public_url>` when configured.
- Webapp auto-provisioning on create: when `provision_webapp` is enabled on `POST /api/v1/instances`, the control plane generates a strong random password, returns `webapp: { username, password, url }` **once** in the initial `201 Created` response (omitted on idempotent replays and never stored in job results or logs), and scrubs the password from the job payload once the job completes. The node agent configures `webapp.enabled`, `webapp.host`, `webapp.port`, optional `webapp.public_url`, and sets the password via Podman exec (`hermes webapp password --username <user> --password-stdin`, argv array, no shell interpolation), rolling back the created container if any step fails.
- Runtime metadata in heartbeats and `GET /api/v1/fleet`: optional `version` (from container/image labels `backplane.version` / `hermes.version` / `org.opencontainers.image.version`, falling back to a one-time `hermes --version` exec probe during create/start/update cached while the image and digest remain unchanged; `null` when unavailable), `image_digest` and `image_created_at` (from container inspect and best-effort Podman image inspect), `profile`, and `desktop_status` (`available`, `computer_use_ready`, `display`, `detail`); `computer_use_ready` stays `false` until explicitly confirmed by a running desktop runtime.
- Resource limits: `memory_bytes`, `cpus`, `shm_bytes`, and `pids_limit` (`PidsLimit`) are enforced by Podman on container creation and recreation (such as `update_instance`). `PATCH /api/v1/instances/{id}/resources` is spec-only: it validates and commits a new spec revision immediately (rejecting active jobs or unmanaged containers) and takes effect on the next container recreate/update. `POST /api/v1/instances/{id}/resources/apply` enqueues a durable `update_resources` job that applies `memory_bytes`, `cpus`, and `pids_limit` live via Podman's container update API and increments the spec revision only on success; live `shm_bytes` changes are unsupported by Podman and return an explicit error requiring container recreate (`PATCH /resources` followed by `POST /update`). `disk_bytes` is validated and persisted as advisory metadata only because rootless Podman cannot enforce per-volume disk quotas without host filesystem/project quota support.
- Archive completeness: `export_instance` and `archive_instance` prefer running a Python 3 `zipfile` script inside the running managed container (via Podman exec argv array) so rootless subuid-owned files such as `.env` are included; if the container is unavailable or exec fails, the agent falls back to host-side ZIP creation and truthfully sets `partial` and `skipped_unreadable` in the job result when permission errors skip unreadable entries.
- Control plane endpoints: `GET /healthz`, `POST /api/v1/agents/heartbeat`, `GET /api/v1/fleet`, `GET /api/v1/openapi.json`, plus the lifecycle endpoints above.
- SQLite persistence with embedded SQLx migrations; deterministic instance IDs from `(node_id, container_name)`; unmanaged containers remain read-only and are rejected by mutation actions.
- OpenAPI 3.1 export and generated TypeScript SDK with `@tanstack/svelte-query` options.
- SvelteKit console pages with English / Simplified Chinese i18n and mobile-friendly responsive layout (collapsible mobile header + slide-over navigation drawer, stacked cards on phones for nodes/instances/ports, and viewport-fitted dialogs): fleet overview (`/`) with operations summary, version drift warnings, node/instance filters, runtime profile/version/digest/desktop metadata, Create Instance dialog (Headless/Desktop profile selector), and managed-instance actions; instance detail (`/instances/[id]`) with overview strip, Runtime & Desktop metadata, lifecycle controls (`Start`, `Stop`, `Restart`, `Update Hermes`, `Edit resources`, and unified `Remove` dialog), live job status with admin-only ZIP artifact download, host platform capabilities, and ports.
- OS abstraction layer with a Linux Tier 1 adapter, macOS path/capability adapter, Windows/FreeBSD capability descriptors, and test fakes.
- Single-binary control plane with embedded static assets, SPA fallback, MIME detection, cache headers, and a hash-based CSP for SvelteKit's inline bootstrap script.

**Not included yet**

Backups/restores, log streaming over SSE/WebSocket, automatic Cloudflare route management, multi-tenant OIDC/RBAC, quotas/billing, node certificates, multi-node scheduling, and image upgrades are later Phase 2/Phase 3 work. The console/API still use pilot HTTP Basic auth and the agent uses a Bearer token.

> **Mutation boundary:** Backplane mutates only containers labeled `backplane.managed=true` with the matching `backplane.instance-id`. Existing unmanaged containers such as `hermes-dai` and `hermes-isolated` remain read-only even when their names are similar.

## Architecture

```text
Hermes Desktop / mobile clients
        │ HTTPS + WebSocket (per-instance hostname)
        ▼
instance hostname ──► Cloudflare Tunnel ──► cloudflared (node) ──► Hermes gateway :9120
                                                                  (one container per instance)

Browser (SvelteKit SPA embedded in the control plane)
        │ same-origin /api/v1/*, /healthz
        ▼
backplane-control (Rust: Axum, SQLite, OpenAPI, rust-embed)
        ▲
        │ outbound HTTPS POST /api/v1/agents/heartbeat (Bearer token)
        │
backplane-agent (Rust: backplane-platform + Podman REST over Unix socket)
        │
        ▼
Podman containers on the host (Hermes instances)
```

The control plane stores inventory, job state, and managed instance specs. It does not proxy user chat traffic. The node agent reports host facts, platform capabilities, and container state; for jobs it executes only typed lifecycle operations behind the managed-container label guard and reports the result back to the control plane.

## Platform support

All OS-specific code lives in `crates/backplane-platform` behind `HostPlatform`, `ContainerRuntime`, `ServiceManager`, `IngressConnector`, and `SystemProbe` traits. Business crates do not branch on `target_os`. Every heartbeat carries a `platform` capability block (`os`, `arch`, `tier`, runtime kind/version, service manager, ingress, capabilities, limitations).

| Tier | Platform | Runtime and service model | Phase 1 state |
| --- | --- | --- | --- |
| **Tier 1** | Linux (`x86_64`, `arm64`) | Rootless Podman over Unix socket; systemd user units / Quadlet | Full adapter, tests, deployment path |
| **Tier 1** | macOS (Apple Silicon first) | Podman machine (Linux VM); `launchd` user agents | Path/capability adapter and tests; full VM integration tracked for later |
| **Tier 2** | Windows (`x64`, `arm64`) | WSL2 or Podman machine; Windows SCM | Capability descriptor and compile-time checks; non-gating |
| **Tier 2** | FreeBSD (`amd64`) | Linux VM or remote Podman endpoint; `rc.d`/daemon | Capability descriptor and compile-time checks; non-gating |

See [ADR 0002](docs/adr/0002-platform-abstraction.md) for the full contract and limitations.

## API contract and code generation

Rust domain and API types are the single source of truth. Do not hand-write fetch paths, request/response interfaces, or duplicate enums in `web/`.

```text
Rust domain/API types
  -> utoipa OpenAPI 3.1 (openapi.json)
  -> @hey-api/openapi-ts
  -> web/src/lib/api/generated/ (client + types + SDK + TanStack Query options)
```

Regenerate the contract and client:

```bash
bash scripts/gen-sdk.sh
```

`scripts/check.sh` regenerates both and fails if the generated files differ from the committed copies. Treat `web/src/lib/api/generated/` as read-only output.

## Quick start

### Prerequisites

- Rust stable toolchain (edition 2024, MSRV 1.85; `rustfmt` and `clippy` installed)
- Node.js 22 or newer and `pnpm`
- For the node agent: Podman and a rootless Podman socket

### 1. Install web dependencies

```bash
pnpm --dir web install
```

### 2. Run the control plane

The control plane fails closed when required auth variables are missing. The values below are local development examples only.

```bash
export BACKPLANE_BIND="127.0.0.1:8080"
export BACKPLANE_DATABASE_URL="sqlite://backplane.db"
export BACKPLANE_ADMIN_USER="ops"
export BACKPLANE_ADMIN_PASSWORD="dev-only-password"
export BACKPLANE_AGENT_TOKEN="dev-only-agent-token"

cargo run -p backplane-control
```

### 3. Run the node agent

Send one heartbeat and exit:

```bash
cargo run -p backplane-agent -- \
  --control-url "http://127.0.0.1:8080" \
  --agent-token "dev-only-agent-token" \
  --node-id "11111111-2222-3333-4444-555555555555" \
  --node-name "node-01" \
  --podman-socket "/run/user/$(id -u)/podman/podman.sock" \
  --once
```

Remove `--once` to run continuously with exponential backoff (capped at 60 seconds). Every flag also accepts the matching `BACKPLANE_*` environment variable: `BACKPLANE_CONTROL_URL`, `BACKPLANE_AGENT_TOKEN`, `BACKPLANE_NODE_ID`, `BACKPLANE_NODE_NAME`, `BACKPLANE_PODMAN_SOCKET`, `BACKPLANE_DATA_ROOT`, `BACKPLANE_ARCHIVE_ROOT` (default `<data_root>/../archives`), `BACKPLANE_INTERVAL_SECS`, `BACKPLANE_READY_TIMEOUT_SECS`. `backplane-control` also accepts `BACKPLANE_ARCHIVE_ROOT` (or derives `<BACKPLANE_DATA_ROOT>/../archives`) so both binaries share the archive directory in the single-node pilot (multi-node artifact upload from remote agents is future work).

### 4. Run the console in development

```bash
pnpm --dir web dev
```

Vite proxies `/api` and `/healthz` to `http://127.0.0.1:8080`.

### 5. Build the single binary

Build the static console first, then compile the control plane with the assets embedded:

```bash
bash scripts/build-web.sh
cargo build --release -p backplane-control -p backplane-agent
```

The production control-plane binary serves the embedded console without an external `web/` directory or Node runtime.

## API endpoints

| Method and path | Auth | Purpose |
| --- | --- | --- |
| `GET /healthz` | Public | Liveness probe (`{"ok":true}`) |
| `POST /auth/login` | Public (rate-limited) | Authenticate username/password, rotate session, set `HttpOnly` `backplane_session` cookie, and return `SessionInfo` + `csrf_token` |
| `GET /auth/session` | Session cookie or Basic | Return current authenticated principal, role, and session-bound `csrf_token` |
| `POST /auth/logout` | Session cookie (+ CSRF) or Basic | Revoke current session and clear `backplane_session` cookie |
| `POST /auth/sessions/{id}/revoke` | Owner (`session` + CSRF or Basic) | Revoke a specific session ID immediately |
| `GET /api/v1/audit` | Owner (`session` or Basic) | Query paginated security and mutation audit events (`limit`, `offset`, `since`, `actor`, `action`, `outcome`) |
| `POST /api/v1/agents/heartbeat` | Bearer `BACKPLANE_AGENT_TOKEN` | Accept a node heartbeat, upsert inventory, and return `HeartbeatAck` with up to 1 claimed job (`202 Accepted`) |
| `POST /api/v1/agents/jobs/{job_id}/result` | Bearer `BACKPLANE_AGENT_TOKEN` | Record terminal `succeeded`/`failed` result for a running job (`200 OK`) |
| `GET /api/v1/fleet` | Any authenticated role (`session` or Basic) | Return the `FleetSnapshot` including managed metadata (`managed`, `profile`, `version`, `image_digest`, `image_created_at`, `desktop_status`, `desired_state`, `revision`, `last_job_id`) |
| `POST /api/v1/instances` | Owner (`session` + CSRF or Basic) | Create a Backplane-managed instance spec (defaults to `desktop` profile when omitted; optional `public_url`, `webapp_username`, `provision_webapp`, limits), revision 1, and `create_instance` job (`201 Created`, optional `Idempotency-Key`); returns one-time `webapp` credentials on initial creation only |
| `POST /api/v1/instances/{id}/actions` | Owner or Operator (`session` + CSRF or Basic) | Enqueue `start`, `stop`, `restart`, or `delete` on a managed instance (`202 Accepted`, optional `Idempotency-Key`) |
| `POST /api/v1/instances/{id}/remove` | Owner or Operator (`session` + CSRF or Basic) | Enqueue `delete`, `archive`, or `export` (with optional `delete_data` for `delete`/`archive`) on a managed instance (`202 Accepted`, optional `Idempotency-Key`) |
| `POST /api/v1/instances/{id}/update` | Owner (`session` + CSRF or Basic) | Enqueue an `update_instance` job to deploy a target image with backup/readiness/rollback (`202 Accepted`, optional `Idempotency-Key`); spec and revision update only on success |
| `PATCH /api/v1/instances/{id}/resources` | Owner (`session` + CSRF or Basic) | Spec-only update: validate and persist updated `memory_bytes`, `cpus`, `shm_bytes`, `pids_limit`, and advisory `disk_bytes` to a new spec revision (`200 OK`, applies on next recreate/update) |
| `POST /api/v1/instances/{id}/resources/apply` | Owner (`session` + CSRF or Basic) | Live apply: enqueue an `update_resources` job (`202 Accepted`, optional `Idempotency-Key`) to update memory/CPU/PID limits via Podman update API; spec revision increments only on success; live `shm_bytes` changes fail explicitly requiring recreate |
| `GET /api/v1/jobs/{id}` | Any authenticated role (`session` or Basic) | Inspect durable lifecycle job status, attempts, error, and result (`200 OK`) |
| `GET /api/v1/jobs/{id}/artifact` | Owner or Operator (`session` or Basic) | Download the ZIP archive (`application/zip`) produced by a succeeded `export_instance` or `archive_instance` job (prefers in-container Python zipfile to include subuid `.env`; host fallback reports `partial`/`skipped_unreadable`) |
| `GET /api/v1/openapi.json` | Any authenticated role (`session` or Basic) | Return the OpenAPI 3.1 document |
| `GET /` and extensionless app routes | Any authenticated role (`session` or Basic) | Serve embedded SPA; missing files with extensions return 404 |
| Unknown `/api/*` | Any authenticated role (`session` or Basic) | JSON 404 (never SPA HTML) |

## Verification

Run the full verification pipeline (frontend build, Rust formatting/clippy/tests, Svelte check/build, OpenAPI/SDK regeneration, and drift check):

```bash
bash scripts/check.sh
```

Run individual checks:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
pnpm --dir web check
pnpm --dir web build
bash scripts/gen-sdk.sh
```

## Deployment

The Phase 1 deployment uses two systemd user services on Linux (`backplane-control.service` and `backplane-agent.service`) with environment files managed outside Git. See [docs/deployment.md](docs/deployment.md) for host layout, service setup, health checks, and rollback notes.

Operational constraints:

- Keep `backplane.env` and `agent.env` at mode `0600`; never commit secrets or real hostnames.
- Bind the control plane to `127.0.0.1:8787` behind Cloudflare Tunnel for hardened production (see [docs/security-hardening.md](docs/security-hardening.md) and [deploy/cloudflared/README.md](deploy/cloudflared/README.md)).
- Separate the admin console hostname and node agent hostname; never put Cloudflare Access in front of Hermes instance URLs (use each Hermes instance's own login gate).
- Validate host and repository security posture with `bash scripts/security-preflight.sh` and the [security acceptance checklist](docs/security-acceptance.md).

## Repository layout

```text
crates/
  backplane-domain/        Shared types, InstanceState mapping, API error envelope
  backplane-platform/      OS abstraction, capability descriptors, Linux adapter, fakes
  backplane-control/       Axum server, SQLite store, auth, OpenAPI, static embedding
  backplane-agent/         Node agent CLI, Podman discovery, heartbeat loop
web/
  src/lib/api/generated/   Generated SDK and TanStack Query options (do not edit)
  src/lib/api/client.ts    Same-origin client setup and localized error formatting
  src/lib/i18n/            Lightweight EN / zh-CN dictionaries and reactive locale state
  src/lib/components/ui/   Vendored shadcn-svelte components (62 installed)
  src/lib/components/app/  Project wrappers (badge, panel, table, locale switcher, etc.)
  src/lib/components/patterns/  App shell, fleet tables, lifecycle dialogs and job status
  src/routes/              `/`, `/instances/[id]`
scripts/
  build-web.sh             Builds web/ and writes web/build
  gen-sdk.sh               Exports OpenAPI and regenerates the TypeScript SDK
  check.sh                 Full verification pipeline
  security-preflight.sh    Read-only host and repository security audit (PASS/WARN/FAIL)
  rotate-credentials.sh    Safe openssl credential generator into 0600 secret files
docs/                      Spec, ADRs, plan, deployment, security, UI and skill matrices
deploy/                    systemd unit templates, env examples, and cloudflared ingress guide
```

## Documentation

- [Documentation index](docs/README.md)
- [Product and architecture spec](docs/specs/backplane-product-spec.md)
- [Platform abstraction and OS tiers (ADR 0002)](docs/adr/0002-platform-abstraction.md)
- [Phase 1 implementation plan](docs/superpowers/plans/2026-12-29-backplane-phase-1-foundation.md)
- [Deployment guide](docs/deployment.md)
- [Security hardening plan](docs/security-hardening.md)
- [Security acceptance checklist](docs/security-acceptance.md)
- [Cloudflare Tunnel & Access guide](deploy/cloudflared/README.md)
- [Security architecture (sessions, RBAC, CSRF, audit)](docs/security.md)
- [UI component usage matrix](docs/ui/component-usage.md)
- [Installed shadcn-svelte inventory](docs/ui/installed-components.json)
- [Agent constraints](AGENTS.md)
- [Project skills and Rust skill matrix](docs/skills/README.md)
- [Frontend guide](web/README.md)

## Security notes

- **Session auth & RBAC (Phase 1a):** Console/API clients authenticate via `POST /auth/login` (`HttpOnly`, `SameSite=Strict`, `Secure` on HTTPS/`X-Forwarded-Proto: https` cookie `backplane_session`; 12h absolute / 30m idle TTL; SHA-256 token hash only in SQLite; rotated on login) with session-bound `X-CSRF-Token` and `Origin` validation on writes. Legacy HTTP Basic auth remains enabled by default (`BACKPLANE_ALLOW_BASIC_AUTH=true`) as an `owner` fallback for automation and emergency access. Additional users/roles (`owner`, `operator`, `support`, `viewer`) are supported via `BACKPLANE_USERS` or the SQLite `admin_users` table. See [docs/security.md](docs/security.md) for the full RBAC matrix, login rate limiting (5 failures -> 15 min lockout with `429` + `Retry-After`), security headers, and `GET /api/v1/audit` audit log.
- `backplane-control` uses constant-time credential comparison and refuses to start if required auth variables are missing.
- The agent uses structured Podman REST calls over the Unix socket and authenticates via `Authorization: Bearer <BACKPLANE_AGENT_TOKEN>`; it does not build shell commands.
- All responses receive `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `X-Frame-Options: DENY`, `Permissions-Policy`, CSP with `frame-ancestors 'none'` (merged with the SHA-256 hashes of inline scripts extracted from the embedded `index.html`), `Cache-Control: no-store` on `/api/*` and `/auth/*`, and `Strict-Transport-Security` when served over HTTPS/`X-Forwarded-Proto: https`. Rebuild `backplane-control` whenever `web/build` changes.
- The repository contains no real patient data, tokens, or production credentials.
- For Pangolin host hardening, Cloudflare Tunnel hostname separation, Cloudflare Access/WAF rules, credential rotation (`scripts/rotate-credentials.sh`), read-only host audits (`scripts/security-preflight.sh`), and incident response, see [docs/security-hardening.md](docs/security-hardening.md) and [docs/security-acceptance.md](docs/security-acceptance.md).

## Roadmap

- **Phase 2 (completed slice):** managed instance specs/revisions, durable jobs, agent job claim/result, and create/start/stop/restart/delete for labeled containers.
- **Phase 2 (remaining):** log streaming, backup/restore, automatic Cloudflare route management, upgrades, and per-instance auth provisioning.
- **Phase 3:** node enrollment/certificates, scheduler and resource accounting, org/user RBAC + SSO, custom domains, quotas/usage, policy for explicit admin-agent intervention, and agent auto-update.
