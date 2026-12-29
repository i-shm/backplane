# Backplane

Backplane is a self-hosted control plane for Hermes Agent fleets. It pairs a single Rust control-plane binary with one Rust node agent per host and an embedded SvelteKit console. The product manages isolated Hermes containers, host capacity, and per-instance endpoints while keeping each instance on its own container and volume boundary.

## At a glance

- **Current phase:** Phase 1, read-only fleet foundation.
- **Control plane:** Rust (Axum + Tokio + SQLx/SQLite), with an OpenAPI 3.1 contract generated from Rust types.
- **Node agent:** Rust agent using the Podman REST API over a Unix socket; no shell command construction.
- **Console:** Svelte 5 + SvelteKit static SPA embedded in the control-plane binary; no Node runtime in production.
- **API client:** Rust -> `utoipa` OpenAPI -> `@hey-api/openapi-ts` TypeScript SDK and TanStack Query options.
- **UI layer:** `shadcn-svelte` with all 62 official components installed and tracked; an admin catalog lives at `/system/components`.
- **Platform model:** all OS-specific code lives in `crates/backplane-platform`; Linux and macOS are Tier 1, Windows and FreeBSD are Tier 2.

## Status and scope

Phase 1 is implemented and deployed in a read-only form.

**Implemented**

- Node agent heartbeat, idempotent node/instance inventory, and stale-node detection (30 seconds).
- Control plane endpoints: `GET /healthz`, `POST /api/v1/agents/heartbeat`, `GET /api/v1/fleet`, `GET /api/v1/openapi.json`.
- SQLite persistence with embedded SQLx migrations; deterministic instance IDs from `(node_id, container_name)`.
- OpenAPI 3.1 export and generated TypeScript SDK with `@tanstack/svelte-query` options.
- SvelteKit console pages: fleet overview (`/`), read-only instance detail (`/instances/[id]`), and the 62-component catalog (`/system/components`).
- OS abstraction layer with a Linux Tier 1 adapter, macOS path/capability adapter, Windows/FreeBSD capability descriptors, and test fakes.
- Single-binary control plane with embedded static assets, SPA fallback, MIME detection, cache headers, and a hash-based CSP for SvelteKit's inline bootstrap script.

**Not included in Phase 1**

Instance creation, start/stop/restart/delete/upgrade, job queues, log streaming over SSE/WebSocket, automatic Cloudflare route management, backups/restores, multi-tenant OIDC/RBAC, quotas/billing, and node certificates are Phase 2/Phase 3 work. Phase 1 has pilot HTTP Basic auth for the console/API and a Bearer token for the agent.

> **Read-only boundary:** Phase 1 never mutates containers or node configuration. The console and API expose inventory derived from agent heartbeats only.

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

The control plane stores inventory and metadata. It does not proxy user chat traffic. The node agent reports host facts, platform capabilities, and container state; in later phases it will execute typed, idempotent jobs through the same platform abstraction.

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

Remove `--once` to run continuously with exponential backoff (capped at 60 seconds). Every flag also accepts the matching `BACKPLANE_*` environment variable: `BACKPLANE_CONTROL_URL`, `BACKPLANE_AGENT_TOKEN`, `BACKPLANE_NODE_ID`, `BACKPLANE_NODE_NAME`, `BACKPLANE_PODMAN_SOCKET`, `BACKPLANE_INTERVAL_SECS`.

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
| `POST /api/v1/agents/heartbeat` | Bearer `BACKPLANE_AGENT_TOKEN` | Accept a node heartbeat and upsert node/instance inventory (`202 Accepted`) |
| `GET /api/v1/fleet` | HTTP Basic admin credentials | Return the read-only `FleetSnapshot` |
| `GET /api/v1/openapi.json` | HTTP Basic admin credentials | Return the OpenAPI 3.1 document |
| `GET /` and extensionless app routes | HTTP Basic admin credentials | Serve embedded SPA; missing files with extensions return 404 |
| Unknown `/api/*` | HTTP Basic admin credentials | JSON 404 (never SPA HTML) |

## Verification

Run the full Phase 1 pipeline (frontend build, Rust formatting/clippy/tests, Svelte check/build, OpenAPI/SDK regeneration, and drift check):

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
- The control plane listens on `8787` in the current deployment; keep it on a trusted network or behind TLS.
- When exposing the console through Cloudflare Tunnel, do not put Cloudflare Access in front of Hermes instance URLs; use each Hermes instance's own login gate.

## Repository layout

```text
crates/
  backplane-domain/        Shared types, InstanceState mapping, API error envelope
  backplane-platform/      OS abstraction, capability descriptors, Linux adapter, fakes
  backplane-control/       Axum server, SQLite store, auth, OpenAPI, static embedding
  backplane-agent/         Node agent CLI, Podman discovery, heartbeat loop
web/
  src/lib/api/generated/   Generated SDK and TanStack Query options (do not edit)
  src/lib/api/client.ts    Same-origin client setup and error formatting
  src/lib/components/ui/   Vendored shadcn-svelte components (62 installed)
  src/lib/components/app/  Project wrappers (badge, panel, table, button, etc.)
  src/lib/components/patterns/  App shell and fleet tables
  src/routes/              `/`, `/instances/[id]`, `/system/components`
scripts/
  build-web.sh             Builds web/ and writes web/build
  gen-sdk.sh               Exports OpenAPI and regenerates the TypeScript SDK
  check.sh                 Full verification pipeline
docs/                      Spec, ADRs, plan, deployment, UI and skill matrices
deploy/                    systemd unit templates and environment examples
```

## Documentation

- [Documentation index](docs/README.md)
- [Product and architecture spec](docs/specs/backplane-product-spec.md)
- [Platform abstraction and OS tiers (ADR 0002)](docs/adr/0002-platform-abstraction.md)
- [Phase 1 implementation plan](docs/superpowers/plans/2026-12-29-backplane-phase-1-foundation.md)
- [Deployment guide](docs/deployment.md)
- [UI component usage matrix](docs/ui/component-usage.md)
- [Installed shadcn-svelte inventory](docs/ui/installed-components.json)
- [Agent constraints](AGENTS.md)
- [Project skills and Rust skill matrix](docs/skills/README.md)
- [Frontend guide](web/README.md)

## Security notes

- Phase 1 auth is pilot-only: HTTP Basic for the console/admin API and a Bearer token for the agent. Phase 3 replaces this with OIDC/RBAC and per-node credentials.
- `backplane-control` uses constant-time credential comparison and refuses to start if required auth variables are missing.
- The agent uses structured Podman REST calls over the Unix socket; it does not build shell commands.
- Static HTML gets a CSP whose `script-src` allows the SHA-256 hashes of inline scripts extracted from the embedded `index.html`. Rebuild `backplane-control` whenever `web/build` changes.
- The repository contains no real patient data, tokens, or production credentials.

## Roadmap

- **Phase 2:** instance specs and revisions, jobs/worker, lifecycle operations, log streaming, backup/restore, Cloudflare route management, and per-instance auth provisioning.
- **Phase 3:** node enrollment/certificates, scheduler and resource accounting, org/user RBAC + SSO, custom domains, quotas/usage, policy for explicit admin-agent intervention, and agent auto-update.
