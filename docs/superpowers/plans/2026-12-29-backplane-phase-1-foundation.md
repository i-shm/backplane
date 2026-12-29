# Backplane Phase 1 — Foundation and Read-Only Fleet Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build the Backplane repository foundation and a working read-only vertical slice: Rust control plane + SQLite, Rust node agent discovery/heartbeat, OpenAPI + Hey API TypeScript SDK, Svelte 5/SvelteKit console with every shadcn-svelte component installed/catalogued, embedded into one Rust binary.

**Architecture:** Rust workspace with `backplane-domain` (shared types), `backplane-control` (axum API, SQLite, OpenAPI, embedded Svelte build), and `backplane-agent` (Podman REST over Unix socket, outbound heartbeat). Frontend is SvelteKit static SPA built by Vite and embedded with `rust-embed`. No mutations, jobs, authz, scheduler or Cloudflare management in Phase 1.

**Tech Stack:** Rust 2024 edition; axum, tokio, sqlx/SQLite, utoipa + utoipa-axum, rust-embed, reqwest/hyper Unix socket, zbus (read-only systemd/version probe if needed); Svelte 5, SvelteKit + adapter-static, Tailwind CSS 4, shadcn-svelte (Mira / Neutral / Radius 0), TanStack Query/Table/Virtual, Superforms + Formsnap; `@hey-api/openapi-ts` (`@hey-api/client-fetch`, `@hey-api/typescript`, `@hey-api/sdk`, `@tanstack/svelte-query`).

**Spec:** `docs/specs/backplane-product-spec.md`

## Global Constraints

- Product name: **Backplane**. No occurrence of Talaria in UI, docs or code except historical notes.
- Phase 1 is read-only: no start/stop/restart/create/delete/upgrade endpoints, no job queue, no node enrollment tokens. Console Basic auth + agent Bearer token are pilot auth only; Phase 3 replaces them with OIDC/RBAC and mTLS.
- One source of truth: Rust domain/API types -> `utoipa` OpenAPI -> `@hey-api/openapi-ts` output. Do not hand-write fetch paths, request/response types or duplicate enums in `web/`.
- No Node/Python/PostgreSQL/Redis runtime in production. SQLite only in `backplane-control`; frontend never opens it.
- All official shadcn-svelte components must be installed with `pnpm dlx shadcn-svelte@latest add --all` (Chart included) during frontend bootstrap, then listed in `docs/ui/component-usage.md` and reachable in `/system/components` and/or real product screens. Do not use fake marketing pages.
- `$lib/components/ui/**` is vendored source; business code imports only `$lib/components/app/*` and `$lib/components/patterns/*`. Do not introduce TanStack Form, TanStack Router or React.
- All 51 Rust skills stay linked under `.agents/skills/`; consult `rust-router`, `rust-skills`, `rust-best-practices`, `rust-core`, `coding-guidelines` and relevant focused skills; update `docs/skills/usage-matrix.md` after each phase.
- Platform abstraction is mandatory (`docs/adr/0002-platform-abstraction.md`): OS-specific code only in `backplane-platform`; business crates must not branch on `cfg!(target_os)`. Linux/macOS are Tier 1, Windows/FreeBSD Tier 2. Every heartbeat reports a platform capability block.
- No secrets, `.env*`, real patient data or repository-external files in generated code/tests.
- Build must be reproducible offline after dependencies are installed: web build first, then Rust embed; `scripts/check.sh` regenerates OpenAPI/SDK and fails on diff.

## Review Focus

- **Stale heartbeat semantics:** a node with no heartbeat for 30s becomes `offline`, and its instances show stale/unknown health instead of remaining falsely `running`.
- **Container state mapping:** Podman statuses (`running`, `exited`, `created`, `paused`, `dead`) map deterministically to `InstanceState`; unknown statuses become `degraded`/`failed`, never panic.
- **Embed boundary:** `GET /instances/123` returns `index.html`, a missing `*.js` returns 404 (not HTML), API routes are never shadowed by SPA fallback, and the binary works when `web/build` is absent at runtime.
- **Contract drift:** changing a Rust response field or enum changes `openapi.json` and generated TS; the check script must fail if generated files are stale.
- **Component coverage:** `add --all` inventory equals the documented catalog; every installed component is imported and rendered without console errors; business imports bypass `ui/**` nowhere.

## File Structure

```
Cargo.toml                                  workspace
rust-toolchain.toml                         stable toolchain pin
crates/backplane-domain/src/lib.rs          shared types, InstanceState mapping, API errors
crates/backplane-platform/src/lib.rs        HostPlatform traits, capabilities, paths, tiers
crates/backplane-platform/src/linux.rs      Tier 1 Linux adapter (rootless Podman/systemd)
crates/backplane-platform/src/macos.rs      Tier 1 macOS detection/paths/launchd adapter
crates/backplane-platform/src/windows.rs    Tier 2 capability stub/adapter
crates/backplane-platform/src/freebsd.rs    Tier 2 capability stub/adapter
crates/backplane-platform/src/fake.rs       deterministic test platform/runtime
crates/backplane-control/src/main.rs        server entrypoint + config
crates/backplane-control/src/lib.rs         router assembly, AppState
crates/backplane-control/src/config.rs      env config
crates/backplane-control/src/db.rs          SQLite pool + migrations
crates/backplane-control/src/auth.rs        Basic console auth + Bearer agent auth
crates/backplane-control/src/routes/*.rs    health, fleet, heartbeat, auth
crates/backplane-control/src/openapi.rs     utoipa OpenAPI definition
crates/backplane-control/src/bin/backplane-openapi.rs  spec dump binary
crates/backplane-control/migrations/0001_init.sql
crates/backplane-control/tests/api.rs
crates/backplane-agent/src/main.rs          CLI + run loop
crates/backplane-agent/src/config.rs
crates/backplane-agent/src/podman.rs        Podman REST over Unix socket
crates/backplane-agent/src/report.rs        snapshot -> AgentHeartbeat
crates/backplane-agent/tests/heartbeat.rs
web/                                        SvelteKit app
web/openapi-ts.config.ts
web/src/lib/api/generated/                  generated SDK (do not hand-edit)
web/src/lib/components/ui/                  vendored shadcn-svelte
web/src/lib/components/app/                 project wrappers
web/src/lib/components/patterns/            composed workbench patterns
web/src/routes/+layout.ts                   ssr=false, prerender=false
web/src/routes/+layout.svelte               QueryClient provider + shell
web/src/routes/+page.svelte                 fleet dashboard
web/src/routes/instances/[id]/+page.svelte  instance detail read-only
web/src/routes/system/components/+page.svelte  full component catalog
web/build/                                  build output (gitignored except .gitkeep)
scripts/check.sh                            full verification pipeline
scripts/build-web.sh                        pnpm build + placeholder guard
scripts/gen-sdk.sh                          OpenAPI export + hey-api generation
```

---

### Task 1: Workspace scaffold and tooling

**Files:** create `Cargo.toml`, `rust-toolchain.toml`, `scripts/check.sh`, `scripts/build-web.sh`, `scripts/gen-sdk.sh`, `web/build/.gitkeep`; update `README.md` and `.gitignore` as needed.

**Interfaces:** workspace members are `crates/backplane-domain`, `crates/backplane-control`, `crates/backplane-agent`. All crates use edition 2024 and a shared `[workspace.dependencies]`.

- [ ] Create the Cargo workspace and empty crate stubs with `cargo metadata --no-deps` (run later by Hermes).
- [ ] Add `scripts/check.sh` (commands: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `pnpm --dir web check`, `pnpm --dir web build`, `scripts/gen-sdk.sh`, `git diff --exit-code` for generated files). It must be runnable from repo root.
- [ ] Add `scripts/build-web.sh` that builds `web` and ensures `web/build/index.html` exists; add `scripts/gen-sdk.sh` calling `cargo run -p backplane-control --bin backplane-openapi -- --out openapi.json` then `pnpm --dir web exec openapi-ts`.
- [ ] Commit scaffold.

**Verification:** workspace metadata parses; scripts are executable; `.gitignore` excludes `web/build/*` except `.gitkeep`.

### Task 2: Domain types and pure state mapping

**Files:** `crates/backplane-domain/src/{lib.rs,model.rs,state.rs,error.rs}` and unit tests.

**Interfaces:**

```rust
pub type NodeId = uuid::Uuid;
pub struct InstanceId(pub String);
pub enum InstanceState { Pending, Provisioning, Running, Degraded, Stopped, Failed, Deleting }
pub enum HealthStatus { Healthy, Unhealthy, Unknown }
pub fn map_podman_state(status: &str, health: Option<HealthStatus>) -> InstanceState;
pub struct NodeSummary { pub id: NodeId, pub name: String, pub status: String, pub last_seen_at: DateTime<Utc>, pub cpu_count: u32, pub memory_total_bytes: u64, pub podman_version: Option<String>, pub agent_version: String }
pub struct InstanceSummary { pub id: InstanceId, pub node_id: NodeId, pub name: String, pub image: String, pub state: InstanceState, pub health: HealthStatus, pub url: Option<String>, pub updated_at: DateTime<Utc> }
pub struct FleetSnapshot { pub generated_at: DateTime<Utc>, pub nodes: Vec<NodeSummary>, pub instances: Vec<InstanceSummary> }
pub struct ApiErrorBody { pub error: ApiErrorDetail }
```

- [ ] Implement `map_podman_state`: `running` -> `Running`, `exited` -> `Stopped`, `created` -> `Pending`, `paused` -> `Degraded`, `dead` -> `Failed`, unknown -> `Degraded`. Pure function; no panic.
- [ ] Derive `Serialize, Deserialize, ToSchema` for API types; serde enum representation must be explicit and stable (`#[serde(rename_all = "snake_case")]`).
- [ ] Unit tests: state mapping table, JSON roundtrip, unknown container state, API error shape.

**Verification:** `cargo test -p backplane-domain` passes.

### Task 2B: Platform abstraction crate and Tier 1 Linux adapter

**Files:** `crates/backplane-platform/src/{lib.rs,capabilities.rs,paths.rs,endpoint.rs,linux.rs,macos.rs,windows.rs,freebsd.rs,fake.rs}`, `Cargo.toml`, unit tests.

**Interfaces (see ADR 0002 for full contract):**

```rust
pub enum OsFamily { Linux, Macos, Windows, Freebsd, Unknown }
pub enum SupportTier { Tier1, Tier2, Unsupported }
pub enum RuntimeKind { PodmanRootless, PodmanMachine, PodmanWsl2, PodmanRemote }
pub trait HostPlatform: Send + Sync {
    fn capabilities(&self) -> PlatformCapabilities;
    fn paths(&self) -> &PlatformPaths;
    fn runtime(&self) -> Arc<dyn ContainerRuntime>;
    fn service_manager(&self) -> Arc<dyn ServiceManager>;
    fn ingress(&self) -> Arc<dyn IngressConnector>;
}
pub fn detect_platform() -> Arc<dyn HostPlatform>;
```

- [ ] Implement `PlatformCapabilities` with `os`, `arch`, `tier`, `runtime_kinds`, `runtime_kind`, `runtime_version`, `service_manager`, `ingress_kind`, `capabilities`, `limitations`; all serializable and included in heartbeat.
- [ ] Implement `HostPlatform`/`ContainerRuntime`/`ServiceManager`/`IngressConnector`/`SystemProbe` trait boundaries and `RuntimeEndpoint` (`UnixSocket`, `NamedPipe`, `TcpTls`, `Ssh`).
- [ ] Implement **Linux Tier 1** adapter: XDG paths, `/proc`/`/sys` host facts, rootless Podman socket discovery (`$XDG_RUNTIME_DIR/podman/podman.sock` or configured), systemd user/Quadlet service metadata; no shell.
- [ ] Implement macOS Tier 1 detection/paths (launchd, Application Support, Podman machine endpoint descriptor) without requiring Podman machine in unit tests; Windows/FreeBSD adapters report their tier and documented limitation descriptors only in Phase 1 (do not claim full runtime support).
- [ ] Implement `FakePlatform`/`FakeRuntime` for agent/control tests; tests assert tier descriptions and endpoint serialization. Agent uses `HostPlatform`/`ContainerRuntime`, not a private Podman trait.

**Verification:** `cargo test -p backplane-platform` passes; Linux detection test runs with temp paths; no OS-specific code exists outside this crate.

### Task 3: Control-plane storage and migrations

**Files:** `crates/backplane-control/migrations/0001_init.sql`, `src/db.rs`, `src/config.rs`, `tests/store.rs`.

**Interfaces:** `AppState { pool: SqlitePool, auth: AuthConfig }`; `Store` functions `upsert_heartbeat(&AgentHeartbeat)`, `mark_stale_nodes(now)`, `fleet_snapshot()`.

SQLite tables:

```sql
CREATE TABLE nodes (
  id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE, status TEXT NOT NULL,
  last_seen_at TEXT NOT NULL, cpu_count INTEGER NOT NULL, memory_total_bytes INTEGER NOT NULL,
  podman_version TEXT, agent_version TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE TABLE instances (
  id TEXT PRIMARY KEY, node_id TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
  name TEXT NOT NULL, image TEXT NOT NULL, state TEXT NOT NULL, health TEXT NOT NULL,
  url TEXT, status_text TEXT, updated_at TEXT NOT NULL, UNIQUE(node_id, name)
);
```

- [ ] Use `sqlx` SQLite with WAL, migrations at startup, and temp-file DB in tests.
- [ ] Upsert nodes and upsert/deduplicate instances from `AgentHeartbeat`; deterministic `InstanceId` from `node_id + container_name` (stable string; do not use random UUID per heartbeat).
- [ ] `mark_stale_nodes` sets `status='offline'` when `last_seen_at < now - 30s`; `fleet_snapshot()` derives offline status and sorts deterministically.
- [ ] Tests: heartbeat upsert idempotent, stale node after threshold, orphan instance replacement on same node, unique name conflict handled.

**Verification:** `cargo test -p backplane-control --test store`.

### Task 4: Control-plane HTTP API, auth and OpenAPI

**Files:** `src/lib.rs`, `src/routes/mod.rs`, `src/routes/health.rs`, `src/routes/fleet.rs`, `src/routes/heartbeat.rs`, `src/auth.rs`, `src/openapi.rs`, `src/bin/backplane-openapi.rs`, `tests/api.rs`.

**Interfaces and routes:**

- `GET /healthz` -> 200 `{"ok":true}` (public).
- `POST /api/v1/agents/heartbeat` -> Bearer `BACKPLANE_AGENT_TOKEN`, consumes `AgentHeartbeat` (`node_id`, `sent_at`, `node`, `instances[]`), returns 202 `{"ok":true}`. No shell.
- `GET /api/v1/fleet` -> HTTP Basic `BACKPLANE_ADMIN_USER`/`BACKPLANE_ADMIN_PASSWORD`, returns `FleetSnapshot`.
- `GET /api/v1/openapi.json` -> Basic auth, returns OpenAPI JSON.
- All API errors use `ApiErrorBody`; missing/invalid auth returns 401; unknown routes under `/api` return JSON 404, not SPA HTML.
- Config loaded from env (`BACKPLANE_BIND`, `BACKPLANE_DATABASE_URL`, `BACKPLANE_ADMIN_USER`, `BACKPLANE_ADMIN_PASSWORD`, `BACKPLANE_AGENT_TOKEN`); startup fails closed if auth env vars are missing.

- [ ] Add auth middleware using constant-time comparisons; document HTTP Basic for console and Bearer for agent.
- [ ] Add `utoipa` annotations and `OpenApi` derive for all routes and domain schemas; implement `backplane-openapi --out <path>` to write deterministic OpenAPI JSON.
- [ ] API tests with `tower::ServiceExt::oneshot`: health public, fleet 401 without Basic/200 with Basic, wrong host not relevant (same-origin), heartbeat 401 without Bearer/202 with Bearer, unknown `/api/...` returns 404 JSON, OpenAPI includes all paths.

**Verification:** `cargo test -p backplane-control --test api` passes; `cargo run -p backplane-control --bin backplane-openapi -- --out openapi.json` writes valid JSON.

### Task 5: Node agent — Podman discovery, heartbeat and CLI

**Files:** `crates/backplane-agent/src/{main.rs,config.rs,podman.rs,report.rs}`, `tests/heartbeat.rs`.

**Interfaces:**

- Config via clap + env: `BACKPLANE_CONTROL_URL`, `BACKPLANE_AGENT_TOKEN`, `BACKPLANE_NODE_ID` (UUID), `BACKPLANE_NODE_NAME`, `BACKPLANE_PODMAN_SOCKET` (default `$XDG_RUNTIME_DIR/podman/podman.sock`), `BACKPLANE_INTERVAL_SECS` (default 10), `--once` flag.
- Trait:

```rust
#[async_trait::async_trait]
pub trait PodmanClient: Send + Sync {
    async fn version(&self) -> Result<String, AgentError>;
    async fn containers(&self) -> Result<Vec<ReportedContainer>, AgentError>;
}
```

- Implement Podman REST over `RuntimeEndpoint` from `backplane-platform` (`hyper`/`http-body-util`; Unix socket on Linux); `version` and `containers` use Podman REST paths; no shell.
- `build_heartbeat(node_id, node_name, host facts, runtime version, PlatformCapabilities, containers)` -> `AgentHeartbeat` with `ReportedContainer` mapping names/images/status/ports/health; include the `platform` block in every heartbeat.
- Run loop posts heartbeat every interval, retries with exponential backoff capped at 60s, logs with tracing; `--once` exits after one attempt with non-zero on failure.
- Unit tests use `FakePlatform`/`FakeRuntime` and a local tiny Unix HTTP fixture; integration test runs `--once` against a local axum mock control server and asserts POST body + Bearer header. Use a fixed UUID fixture and no real containers.

**Verification:** `cargo test -p backplane-agent` passes; `cargo run -p backplane-agent -- --help` shows flags.

### Task 6: OpenAPI snapshot and Hey API SDK generation

**Files:** `web/openapi-ts.config.ts`, `web/package.json`, `web/tsconfig.json` (minimal in this task); update `scripts/gen-sdk.sh`.

**Interfaces:** config must use:

```ts
plugins: [
  '@hey-api/client-fetch',
  '@hey-api/typescript',
  '@hey-api/sdk',
  '@tanstack/svelte-query'
]
```

- [ ] Configure input `../openapi.json`, output `src/lib/api/generated`, `postProcess` optional formatting; do not hand-edit generated folder.
- [ ] Generated client base URL stays relative (same origin) by default; dev proxy handles `/api`.
- [ ] Add a test/script check that running generation is deterministic and that generated `@tanstack/svelte-query.gen.ts` contains fleet query options; do not assert on exact generated file names beyond documented output.

**Verification:** after `scripts/gen-sdk.sh`, `web/src/lib/api/generated` contains client, sdk, types and svelte-query options; rerun produces no diff.

### Task 7: SvelteKit bootstrap, theme and all shadcn-svelte components

**Files:** `web/` SvelteKit app created with Svelte 5 + TypeScript + Tailwind 4; `web/svelte.config.js` (`adapter-static`, fallback `index.html`); `web/vite.config.ts` (dev proxy `/api` -> `http://127.0.0.1:8080`); `web/src/routes/+layout.ts` (`ssr=false`, `prerender=false`); `web/src/app.css`/theme; `web/src/lib/components/ui/**` vendored; `docs/ui/component-usage.md` updated.

- [ ] Scaffold SvelteKit minimal app; configure adapter-static fallback and no SSR/prerender for app routes.
- [ ] Initialize shadcn-svelte with Mira + Neutral + Radius 0, Tailwind CSS 4; run `pnpm dlx shadcn-svelte@latest add --all` (pinned CLI version recorded in `docs/ui/component-usage.md`). Do not omit Chart.
- [ ] Record exact registry inventory and CLI exit status in `docs/ui/component-usage.md`; verify every component folder exists; report any missing/failed component rather than silently patching.
- [ ] Add global fonts (SF Pro fallback stack, Noto Sans CJK SC), density variables and flat/neutral tokens; no gradients, decorative shadows or glass effects.
- [ ] Add `.agents`-visible project constraints compliance: UI wrappers live in `app/` and `patterns/` only after components exist.

**Verification:** `pnpm --dir web check` and `pnpm --dir web build` pass; `docs/ui/component-usage.md` has an entry for every installed component.

### Task 8: Generated SDK dashboard, instance detail and component catalog

**Files:** `web/src/routes/+layout.svelte` (QueryClient provider + shell), `web/src/routes/+page.svelte`, `web/src/routes/instances/[id]/+page.svelte`, `web/src/routes/system/components/+page.svelte`, wrapper components under `app/` and `patterns/`, navigation.

**Interfaces:**

- Root layout creates `QueryClient` (staleTime 10s, retry 1) and provides it to Svelte tree; no server load functions.
- Dashboard uses `createQuery` with generated `getFleetOptions()`; displays summary, node list and instance table. Table logic uses `@tanstack/svelte-table` v9 (Svelte 5 adapter); render with shadcn-svelte Table components; deep links go to `/instances/[id]` (read-only detail from fleet query; no mutation).
- `/system/components` renders one interactive example for every installed component; include every component in `docs/ui/component-usage.md` with the route/section. No console errors; inaccessible or unused components reported.
- Business routes import only `$lib/components/app/*` and `$lib/components/patterns/*`; no business label/color style tokens in `ui/**`.
- Use generated TanStack Query options; no hand-written fetch paths/response interfaces.

**Verification:** `pnpm --dir web check` passes; a Playwright smoke (or documented browser check in `scripts/check.sh`) loads `/`, `/instances/1`, `/system/components` with a fixture API and asserts no console errors and all documented component markers render. Keep Playwright optional if dependency setup blocks; record exact limitation.

### Task 9: Embed SvelteKit build in the Rust binary

**Files:** `crates/backplane-control/src/static_assets.rs`, `src/lib.rs` router update, `tests/spa.rs`, `scripts/build-web.sh`.

**Interfaces:** `#[derive(RustEmbed)] #[folder = "../../web/build"] struct Assets;` (path resolved from control crate manifest). Add fallback handler after API routes: existing asset -> serve with mime; no extension and not `/api/*` -> `index.html`; missing asset with extension -> 404. Security headers: `X-Content-Type-Options`, `Referrer-Policy`, `X-Frame-Options`, basic `Content-Security-Policy`; cache: immutable for `_app/immutable/*`, no-store for `/api/*`, no-cache for index/fallback.

- [ ] Add `rust-embed` + `mime_guess`; handle HEAD/GET; set Content-Type; tests for asset hit, SPA deep-link, missing JS 404, `/api` not swallowed.
- [ ] Ensure build folder absence at runtime still runs because assets are compiled in; document development placeholder requirement in `scripts/build-web.sh`.
- [ ] Update `README.md` run instructions: `scripts/build-web.sh`, `cargo run -p backplane-control`, env vars.

**Verification:** `cargo test -p backplane-control --test spa`; run binary without `web/` present and curl `/` and `/instances/123` and `/api/v1/fleet`.

### Task 10: Full check pipeline and Phase 1 handoff

**Files:** `scripts/check.sh`, `docs/skills/usage-matrix.md`, `docs/ui/component-usage.md`, `README.md`.

- [ ] Run the complete check pipeline; fix only failures in this plan’s scope. Report honestly if a check cannot run (dependency/network) instead of marking it passed.
- [ ] Update `docs/skills/usage-matrix.md` for Phase 1: mark applied/triggered skills with evidence paths; record explicit `N/A` for unused domain skills with reason. All 51 rows remain present.
- [ ] Add a Phase 1 platform acceptance note: Linux adapter tested; macOS detection/path tests; Windows/FreeBSD capability manifests compile; `docs/skills/usage-matrix.md` updated (especially `domain-cloud-native`, `m05-type-driven`, `m13-domain-error`).
- [ ] Final acceptance: single binary serves embedded UI + API; fleet endpoint returns fixture/heartbeat state including platform block; dashboard and component catalog render; OpenAPI/SDK drift check passes; all component inventory accounted for.

**Verification:** `scripts/check.sh` passes or has a written, itemized failure report.
