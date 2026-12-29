# Backplane — Product and Architecture Spec (v0.1)

Status: draft for review, 2026-12-29. Derived from the 2026-12-29 Get笔记 meeting “Hermes Agent 多实例管理产品方案讨论” and the follow-up stack/UI decisions.

## 1. Product

Backplane is a self-hostable control plane for running Hermes Agent instances for many people across the machines they already own.

It turns three meeting pain points into one product:

1. **Resource pooling** — attach platform-owned machines and users' own machines; a node agent reports capacity and the control plane schedules instances onto them.
2. **Network/ingress** — every instance gets an HTTPS hostname (shared platform domain or customer-owned domain) through Cloudflare Tunnel; users connect with the official Hermes Desktop/mobile clients.
3. **Instance management** — lifecycle, image/version, config and skills bundles, domains, backups, permissions and audit in one web console and API.

First customer focus: organizations or individuals who have machines/resources but do not want to operate Hermes containers themselves. The same technology can be sold to a company that runs it for its own staff.

### Non-goals for Phase 1

- No Kubernetes, billing/payments, marketplace, Windows/macOS agents, cross-host live migration, or public SaaS signup.
- No control-plane proxying of end-user chat traffic.
- No shared Hermes instance for multiple people (one owner per Hermes).
- No changing the live Pangolin `hermes-dai` service during Phase 1.

## 2. Roles and boundaries

- **Platform admin**: manages nodes, images, global domains, quotas, audit; sees all orgs.
- **Org owner/admin**: manages org members, nodes owned by the org, instances, domains and permissions.
- **Member**: manages only own instances; can connect to own instance URLs.
- **Instance end user**: uses Hermes Desktop/mobile; only an authenticated owner, not a Backplane account type.
- **Node agent**: one per machine; outbound connection to control plane; executes only signed/typed jobs; no arbitrary shell.

The web console authenticates users with an org/SSO identity (Phase 3: OIDC/Feishu) and enforces org/instance ownership. Each Hermes instance keeps its own Hermes login gate.

## 3. System architecture

```
Hermes Desktop / mobile client
        │ HTTPS + WebSocket
        ▼
instance hostname (Cloudflare Tunnel) ──► node cloudflared ──► Hermes gateway :9120
                                                      (one instance = one container)

Browser console (SvelteKit static, embedded)
        │ same-origin /api/v1 + SSE/WebSocket
        ▼
Backplane control plane (Rust, single binary)
  API · auth/RBAC · inventory · scheduler (Phase 3) · jobs (Phase 2) · domain service
  SQLite (Phase 1) ── SQLx migrations; store boundary allows PostgreSQL later
  static UI assets embedded with rust-embed
        │ outbound HTTPS/WSS + node token/mTLS (Phase 3)
        ▼
Node agent (Rust, static binary, systemd)
  Podman REST API over Unix socket · systemd D-Bus · cloudflared config
  health, logs, backups, idempotent job execution
        │
        ▼
Hermes official `-desktop` image per instance
  isolated volume · network · memory/cpu/shm limits · Bot Screen
```

### Control plane responsibilities

- Durable desired state: orgs, nodes, instance specs/revisions, domain bindings, jobs (Phase 2), backups metadata, audit.
- Ingest agent heartbeats and actual state; compute drift; mark stale nodes/instances.
- Render OpenAPI; serve generated contract; embed/serve SvelteKit static build.
- Manage Cloudflare DNS/tunnel routes via a small ingress provider interface (Cloudflare first; later Tailscale/other).
- Never runs user container workloads; never holds instance chat data.

### Node agent responsibilities

- Register/identify the node; heartbeat capacity (CPU threads, memory, disk, Podman version, labels, cloudflared status).
- Discover `hermes-*` containers; report name, image, state, ports, health.
- Phase 2+: execute typed jobs (`CreateInstance`, `Start`, `Stop`, `Restart`, `Upgrade`, `Backup`, `Restore`, `Move`, `Delete`) with idempotency keys and local execution records.
- Manage rootless Podman Quadlet/unit files under a fixed directory, Podman REST API via Unix socket, systemd via D-Bus. No shell interpolation; arguments are structured.
- Install/update the cloudflared connector route for the node and report connection health.
- Support Linux x86_64/arm64 first; rootless Podman user services and lingering.

### Platform abstraction and support tiers

See `docs/adr/0002-platform-abstraction.md` for the detailed contract. All OS-specific code lives in the `backplane-platform` crate behind `HostPlatform`, `ContainerRuntime`, `ServiceManager`, `IngressConnector` and `SystemProbe` traits; control-plane business logic never branches on `cfg!(target_os)`.

- **Tier 1:** Linux (x86_64/arm64) and macOS. Full support, release-gated builds/tests and smoke path. Linux uses rootless Podman + systemd user/Quadlet; macOS uses Podman machine (Linux VM) + launchd.
- **Tier 2:** Windows and FreeBSD. Build/check and a documented subset; not release-gating. Windows uses WSL2/Podman machine + Windows SCM; FreeBSD uses a Linux VM/remote Podman endpoint + rc.d/daemon.
- Heartbeats report a `platform` capability block (os, arch, tier, runtime kind/version, service manager, ingress, limits). The control plane stores it, exposes it in the fleet API and fails closed when a node cannot satisfy an instance requirement.

## 4. Domain model

Phase 1 entities (SQLite; UUID/opaque ids; timestamps UTC):

- `Node`: `id`, `name`, `status` (`online|offline|degraded`), `last_seen_at`, `cpu_count`, `memory_total_bytes`, `disk_available_bytes`, `podman_version`, `agent_version`, `labels`.
- `Instance`: `id`, `node_id`, `name`, `image`, `state` (`pending|provisioning|running|degraded|stopped|failed|deleting`), `status_text`, `url`, `ports`, `health`, `updated_at`.
- `AgentHeartbeat`: `node_id`, `sent_at`, `node` facts, `instances[]`.
- `FleetSnapshot`: nodes + instances + summary + generated_at.
- `ApiError`: stable `{code, message, details?}` envelope.

Phase 2/3 entities added behind revisions/migrations: `InstanceSpec`/`InstanceRevision`, `Job`, `DomainBinding`, `SecretRef`, `Backup`, `AuditEvent`, `UsageRecord`, `Org`, `User`, `Membership`.

Rules: one container equals one instance; one instance has one owner; `InstanceState` is derived only by a pure mapping from container status plus health; no invalid transition is accepted by API.

## 5. Network and domain model

- Shared platform domain: platform owns zone and tunnel tokens; org/user receives a namespace such as `<org>.<platform-domain>` and instance `<instance>.<org>.<platform-domain>` with validation; top-level/apex changes are forbidden.
- Customer-owned domain: two modes — user creates a CNAME delegation to platform target, or provides a scoped Cloudflare API token limited to the zone. Never request a global token.
- Per-node cloudflared connector managed by the agent; control plane uses Cloudflare API for routes/DNS. Public traffic terminates at the instance gateway; control plane is not in the chat path.
- Hostname must be a first-level subdomain of the platform zone when using free Universal SSL; document this constraint in the UI.
- Never put Cloudflare Access in front of Hermes Webapp; it breaks native Hermes Desktop probing and WebSocket upgrades. Use Hermes's own login gate; console auth is separate.

## 6. API and generated clients

- Versioned JSON API under `/api/v1`; errors use `ApiError`; OpenAPI 3.1 exported from Rust with `utoipa`/`utoipa-axum`.
- TypeScript SDK and TanStack Query options generated by `@hey-api/openapi-ts` with `@hey-api/client-fetch`, `@hey-api/typescript`, `@hey-api/sdk`, `@tanstack/svelte-query`.
- CI/check script regenerates `openapi.json` and generated TS; any diff fails until committed. No manual fetch paths/types in `web/`.
- SSE for status/event updates (Phase 2); WebSocket for logs/terminal (Phase 2+). Phase 1 uses heartbeat + fleet query.
- Auth Phase 1 pilot: HTTP Basic for console/API, Bearer agent token; Phase 3 replaces console auth with OIDC/RBAC and per-node credentials.

## 7. Storage, security, privacy

- Phase 1 SQLite via `sqlx` migrations; store trait/API boundary so PostgreSQL is a later swap. No Redis/queue dependency; jobs are DB rows in Phase 2.
- Secrets never in git, logs or rendered API; redact tokens from errors/audit. Node agent runs under a dedicated Linux user where possible; rootless Podman and systemd user units.
- Instance data is isolated in its own container/volume; agents do not mount another instance's data. Backups are explicit, encrypted at rest later.
- Main-agent intervention in an instance is an explicit instance-level permission: default off; modes `never | read_only | act`; every intervention audited; no shared memory/config. (Phase 2/3; spec only in Phase 1.)

## 8. Packaging and deployment

- Control plane: Rust binary; embeds `web/build` via `rust-embed`; serves API + SPA fallback + static assets (hashed immutable assets, no-cache index). SQLite DB in a data directory.
- Console build: SvelteKit `adapter-static` SPA fallback + Svelte 5; no Node runtime in production. Dev uses Vite proxy `/api` -> control plane.
- Node agent: Rust static binary (musl preferred), systemd unit, config from env/file; distribution checksum verified.
- Dev/CI commands standardized in `scripts/check.sh` (Phase 1) and documented in README.

## 9. Technical decisions

- **Rust** for control plane and agent: low footprint, static binaries, no GC, Podman/systemd integration. Go rejected as the primary choice for this product’s footprint goal; OCaml not used for the full web product.
- **Svelte 5 + SvelteKit + adapter-static**: compiled small runtime, static embed, no Node server.
- **shadcn-svelte** with Mira/Neutral/Radius 0, Tailwind CSS 4, Bits UI, Lucide; all components installed via `add --all` and tracked in `docs/ui/component-usage.md`.
- **TanStack Query/Table/Virtual** for server state and tables; **shadcn Form + Formsnap + Superforms** for forms; no TanStack Router, no TanStack Form, no React.
- **Cloudflare Tunnel + DNS** first ingress provider; provider boundary kept.
- **Product name**: Backplane (replaces rejected working name Talaria).

## 10. Delivery phases

- **Phase 1 — foundation + read-only fleet**: repo, Rust workspace, SQLite, control-plane API (health, agent heartbeat, fleet snapshot, OpenAPI), node agent discovery/heartbeat, generated TS SDK, SvelteKit UI with all shadcn components installed/catalogued, single-binary embed, tests. No mutations.
- **Phase 2 — lifecycle and jobs**: declarative `InstanceSpec`, jobs/worker, create/start/stop/restart/delete, logs SSE/WebSocket, backup/restore, Cloudflare route management, per-instance auth provisioning, idempotency/audit.
- **Phase 3 — multi-node product**: node enrollment/certs, scheduler and resource accounting, org/user/RBAC + SSO, custom domains, quotas/usage, admin agent intervention policy, agent auto-update, Postgres option, packaging.

### Phase 1 acceptance

- `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test --workspace` pass.
- OpenAPI export and Hey API generation are reproducible; CI check has no drift.
- SvelteKit static build is embedded; a single control-plane binary serves `/`, deep links, static content types and API routes without `web/` present at runtime.
- All official shadcn-svelte components are installed and appear in `/system/components` and usage matrix; business routes use generated SDK and TanStack Query/Table.
- Agent heartbeat ingests a fake Podman fixture and `GET /api/v1/fleet` returns it; stale nodes become offline.
- All 51 Rust skills remain linked; `docs/skills/usage-matrix.md` is updated for Phase 1.

## 11. Open decisions (non-blocking)

- Exact license and commercial packaging (internal first; license before external release).
- OIDC provider choice (Feishu OIDC preferred if standard discovery is available).
- Node image source/registry mirror for customers behind restricted networks.
- Cloudflare shared-domain naming/trademark review before public launch.
