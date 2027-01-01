# Rust skill usage matrix

Snapshot: 2026-12-29. Total **51** Rust skills in `docs/skills/rust/`.

Status values: `planned` (not yet exercised), `applied` (rules applied to code/review with evidence), `triggered` (consulted for a specific event, e.g. compiler/LSP), `N/A` (checked and explicitly not applicable; include reason and re-trigger condition).

The matrix is a phase gate: before a phase is accepted, every row is updated. No row is deleted.

## Always-on core and review

- [x] `rust-router` — `applied`: routed Phase 1, Phase 2, and Phase 3 backend/platform/agent design through L3 (`domain-web`, `domain-cloud-native`, `domain-cli`) -> L2 (`m09-domain`, `m12-lifecycle`, `m13-domain-error`, `m15-anti-pattern`) -> L1 (`m05-type-driven`, `m06-error-handling`, `m07-concurrency`); Rust 2024 + MSRV 1.85 configured in `Cargo.toml`.
- [x] `rust-skills` — `applied`: workspace deps/lints (`Cargo.toml`), `thiserror` error types, `BTreeMap` deterministic JSON output, `#[must_use]` and doc comments across `crates/backplane-{domain,platform,control,agent}` including Phase 2 lifecycle and Phase 3 profile/metadata/update/resource modules.
- [x] `rust-best-practices` — `applied`: `unsafe_code = "forbid"`, `missing_docs = "warn"`, redacted `Debug` on secrets (`crates/backplane-control/src/config.rs`, `crates/backplane-agent/src/{config,client}.rs`), `FromStr`/`Display` impls (`crates/backplane-domain/src/{state,lifecycle}.rs`), boxed `FakeRuntimeCall::Create`, grouped rollback context (`UpdateRollbackContext`).
- [x] `rust-core` — `applied`: idiomatic safe Rust implementation across all four workspace crates (`crates/backplane-{domain,platform,control,agent}`) including Phase 2 lifecycle jobs, Phase 3 container rename/update rollback, and Podman REST `PidsLimit`/metadata parsing.
- [x] `coding-guidelines` — `applied`: Rust naming conventions (`as_str`/`from_str`), `format!` over string `+`, `///`/`//!` docs across all crates.
- [x] `rust-review` — `applied`: pre-handoff self-review caught MSRV 1.85 `let_chains` risk, `clippy::collapsible_if` in `lifecycle.rs`, `db.rs`, `fake.rs`, and `jobs.rs`, `too_many_arguments` (`HeartbeatContext`, `UpdateRollbackContext`), `large_enum_variant` (`FakeRuntimeCall`), `Eq` preservation on `InstanceSummary`/`FleetSnapshot`, and managed-instance reconciliation invariants.
- [x] `m15-anti-pattern` — `applied`: eliminated production `unwrap()`/`expect()`, avoided `HashMap` iteration order in API models and container env/labels (`BTreeMap`), avoided `std::env::set_var` via lookup closures (`crates/backplane-control/src/config.rs`).
- [x] `general-security` — `applied`: `unsafe_code = "forbid"`, constant-time auth checks with `subtle` (`crates/backplane-control/src/auth.rs`), fail-closed auth startup, secret redaction in `Debug`/logs, container ID/rename target and job ID validation (`podman.rs`, `client.rs`), strict managed-label guard (`verify_managed_labels`) on all mutations including `rename_container`/`update_instance`, and canonicalized `data_root` containment (`crates/backplane-agent/src/jobs.rs`).
- [ ] `general-debug` — systematic logic-error isolation when tests fail. Phase 1 as needed.
- [ ] `general-syntax` — compiler/syntax error triage. Phase 1 as needed.
- [ ] `lint-hunter` — clippy/compiler error tracing. Phase 1 as needed.

## Language mechanics (m01–m14)

- [ ] `m01-ownership` — ownership/borrow/lifetime decisions in domain and agent code. Phase 1.
- [ ] `m02-resource` — Box/Rc/Arc/Weak and heap ownership choices. Phase 1.
- [ ] `m03-mutability` — interior mutability and borrow conflicts. Phase 1.
- [ ] `m04-zero-cost` — generics/traits/static vs dynamic dispatch for store and clients. Phase 1.
- [x] `m05-type-driven` — `applied`: `InstanceId` newtype, explicit `InstanceState`/`HealthStatus`/`NodeStatus`/`JobStatus`/`JobKind`/`JobResultStatus`/`InstanceAction`/`InstanceProfile`/`OsFamily`/`SupportTier`/`RuntimeKind`/`RuntimeEndpoint` enums, `DesktopStatus`/`InstanceResources`/`ProfileResourceDefaults`, validated `InstanceSpec`, and typed job payloads (`crates/backplane-domain/src/{model,state,lifecycle,platform}.rs`, `crates/backplane-platform/src/types.rs`).
- [x] `m06-error-handling` — `applied`: typed `thiserror` error hierarchies (`DomainError`, `PlatformError`, `ConfigError`, `StoreError`, `ControlError`, `AgentError`) mapped cleanly at boundaries; no production `unwrap()`/`expect()`.
- [x] `m07-concurrency` — `applied`: `Send + Sync` platform/runtime traits, Tokio async HTTP + Unix socket I/O with timeouts, atomic SQLite job claiming (`UPDATE ... RETURNING`), short non-awaiting locks in `FakeRuntime`, graceful shutdown via `tokio::select!`.
- [x] `m09-domain` — `applied`: declarative `InstanceSpec` validation (`[a-z0-9][a-z0-9-]{0,30}`, non-privileged ports `1024..=65535`, image reference/digest syntax, `pids_limit`/`disk_bytes` bounds, profile resource defaults with authoritative explicit overrides), managed vs unmanaged ownership invariants, idempotent job state machine, and heartbeat reconciliation policy (`crates/backplane-domain/src/lifecycle.rs`, `crates/backplane-control/src/db.rs`).
- [ ] `m10-performance` — allocation, cache and hot-path reviews; baseline budgets. Phase 1 budget, Phase 2 benchmark.
- [x] `m11-ecosystem` — `applied`: workspace dependency inheritance (`Cargo.toml`), minimal additive features (`zip = { version = "2", default-features = false, features = ["deflate"] }` avoiding unnecessary C/compression deps) and pure-Rust streaming SHA-256.
- [x] `m12-lifecycle` — `applied`: container creation failure rollback (label-guarded removal on start/readiness failure), image update backup/rename/readiness/rollback sequence, and post-start readiness gating in `crates/backplane-agent/src/jobs.rs`.
- [x] `m13-domain-error` — `applied`: categorized API boundary errors (`crates/backplane-control/src/error.rs`) and transient vs permanent `AgentError::is_retryable()` with capped exponential backoff (`crates/backplane-agent/src/{error,report}.rs`).
- [ ] `m14-mental-model` — document ownership/concurrency mental model for maintainers. Phase 1 docs.

## Domain and application

- [x] `domain-web` — `applied`: stateless Axum handlers with `State<AppState>`, JSON `IntoResponse` errors, Basic/Bearer Tower middleware, `TraceLayer`, and security/cache headers (`crates/backplane-control/src/`).
- [x] `domain-cloud-native` — `applied`: 12-factor env configuration, `/healthz` liveness route, structured `tracing` logs, SIGINT/SIGTERM graceful shutdown, ADR 0002 platform capability reporting (`crates/backplane-{platform,control,agent}`).
- [x] `domain-cli` — `applied`: `clap` derive CLI + `BACKPLANE_*` env layering, explicit config validation, stderr error reporting, and non-zero `ExitCode` on `--once`/startup failure (`crates/backplane-agent/src/{config,main}.rs`, `crates/backplane-control/src/bin/backplane-openapi.rs`).
- [ ] `domain-embedded` — N/A for Phase 1 server/agent; explicit check for no `no_std`/embedded assumptions.
- [ ] `domain-fintech` — N/A for Phase 1 (no money/decimal ledger); re-check when billing arrives.
- [ ] `domain-iot` — N/A for Phase 1 (no MQTT/sensor edge); re-check if edge devices join.
- [ ] `domain-ml` — N/A for Phase 1 (no model inference in Backplane); re-check for future agent analytics.

## Safety, testing and tooling

- [x] `unsafe-checker` — `applied`: audited all four crates for zero `unsafe` blocks/FFI and enforced `[workspace.lints.rust] unsafe_code = "forbid"` in `Cargo.toml`.
- [ ] `cargo-fuzz` — protocol/parser fuzz target plan; exercise in Phase 2 when agent protocol stabilizes. Phase 2.
- [ ] `rust-learner` — verify versions/APIs of chosen crates (axum, utoipa, sqlx, rust-embed). Phase 1 dependency task.
- [ ] `rust-deps-visualizer` — dependency graph review before merge. Phase 1.
- [ ] `rust-symbol-analyzer` — symbol map for control plane/agent after first compile. Phase 1 review.
- [ ] `rust-trait-explorer` — verify trait impls (store/client/error) during review. Phase 1 review.
- [ ] `rust-call-graph` — call graph of heartbeat/fleet path. Phase 1 review.
- [ ] `rust-code-navigator` — definition/reference navigation for reviews. Phase 1 review.
- [ ] `rust-refactor-helper` — safe rename/extract during refactors. As needed.
- [ ] `router` — legacy/internal router; use only if explicitly invoked by another skill. N/A by default.
- [ ] `meta-cognition-parallel` — optional parallel design review of architecture; run once in Phase 1 design review. Phase 1.
- [ ] `rust-daily` — N/A for product code (news/version digest); explicitly re-check only for Rust upgrade planning.
- [ ] `rust-skill-creator` — N/A unless a new reusable project skill is created.
- [ ] `rust-port` — N/A (no porting task in Phase 1); re-check if porting legacy scripts.
- [ ] `pest-specialist` — N/A (no PEG parser planned); re-check if a protocol grammar is added.
- [ ] `ron-specialist` — N/A (JSON/TOML config only); re-check if RON config is introduced.
- [ ] `core-actionbook` — internal selector support; invoke only if a Rust research workflow asks for it.
- [ ] `core-agent-browser` — internal browser helper; N/A unless docs research requires browser.
- [ ] `core-dynamic-skills` — internal crate-skill management; invoke only when explicitly syncing crate skills.
- [ ] `core-fix-skill-docs` — internal skill-doc maintenance; N/A unless fixing generated skill docs.

## Packaging and process skills

- [x] `rust-sveltekit-single-binary` — `applied`: `utoipa` + `utoipa-axum` OpenAPI export (`backplane-openapi`), `rust-embed` static asset serving and extension-aware SPA fallback mounted after API routes (`crates/backplane-control/src/{openapi,static_assets}.rs`), and `scripts/{build-web,gen-sdk,check}.sh`.
- [x] `shadcn-dense-ui-theme` — dense UI, shadcn-svelte boundaries, all-component inventory requirement. Imported 2026-12-29.

## Phase log

- 2026-12-29: snapshot imported; 51 Rust skills linked; no phase accepted yet.
- 2026-12-29: Phase 1 backend/platform/agent Rust foundation pass applied 16 Rust skills + `rust-sveltekit-single-binary`; awaiting Hermes build/test verification and Phase 1 frontend pass.
- 2026-12-29: Phase 2 backend/platform/agent lifecycle slice applied 17 Rust skills (adding `m09-domain`, extending `m05-type-driven`, `m07-concurrency`, `general-security`, `rust-review`, `domain-web`, `domain-cli`); awaiting Hermes verification and Phase 2 web pass.
- 2026-12-29: Phase 2 lifecycle hardening pass applied `m12-lifecycle` (and reinforced `m05-type-driven`, `m06-error-handling`, `m07-concurrency`, `m09-domain`, `domain-cli`, `rust-review`) for spec-driven container `command`, `BACKPLANE_READY_TIMEOUT_SECS` readiness probing, action `host_port` propagation, and create-failure rollback.
- 2026-12-29: Phase 2 instance removal/archive/export pass applied `m11-ecosystem` and reinforced `rust-router`, `rust-skills`, `rust-best-practices`, `rust-core`, `coding-guidelines`, `rust-review`, `m05-type-driven`, `m06-error-handling`, `m07-concurrency`, `m09-domain`, `m12-lifecycle`, `m15-anti-pattern`, `general-security`, `domain-web`, `domain-cli`, and `unsafe-checker` for `POST /api/v1/instances/{id}/remove`, `GET /api/v1/jobs/{id}/artifact`, atomic ZIP archival with symlink/lock/heartbeat filtering and SHA-256 hashing, and platform-isolated rootless Podman data cleanup (`crates/backplane-platform/src/fs_cleanup.rs`); awaiting Hermes verification and OpenAPI/SDK regeneration.
- 2026-12-29: Phase 3 backend slice reinforced `rust-router`, `rust-skills`, `rust-best-practices`, `rust-core`, `coding-guidelines`, `rust-review`, `m05-type-driven`, `m06-error-handling`, `m07-concurrency`, `m09-domain`, `m12-lifecycle`, `m15-anti-pattern`, `general-security`, `domain-web`, `domain-cloud-native`, and `unsafe-checker` for `InstanceProfile` (`headless`/`desktop` with profile-suggested defaults and authoritative explicit limits), runtime metadata (`version`, `image_digest`, `image_created_at`, `profile`, `desktop_status`, migration `0003_phase3_runtime_metadata.sql`), `ContainerRuntime::rename_container` + `UpdateInstance` job with backup/readiness/rollback (`POST /api/v1/instances/{id}/update`), and `pids_limit`/advisory `disk_bytes` + `PATCH /api/v1/instances/{id}/resources`; awaiting Hermes `cargo fmt`/`clippy`/`test` and OpenAPI/SDK regeneration.
- 2026-12-30: Backend lifecycle gaps pass reinforced `rust-router`, `rust-skills`, `rust-best-practices`, `rust-core`, `coding-guidelines`, `rust-review`, `m05-type-driven`, `m06-error-handling`, `m07-concurrency`, `m09-domain`, `m11-ecosystem`, `m12-lifecycle`, `m15-anti-pattern`, `general-security`, `domain-web`, `domain-cloud-native`, and `unsafe-checker` for `CreateInstanceRequest` default `desktop` profile (preserving `InstanceProfile::default() == Headless`), one-time webapp credential provisioning via Podman exec stdin + rollback (redacted `Debug`, payload password scrubbing), Podman image inspect + cached `hermes --version` probe, `JobKind::UpdateResources` + `POST /api/v1/instances/{id}/resources/apply` + `ContainerRuntime::update_container_resources` (explicit live `shm_bytes` error), and in-container Python `zipfile` archive preference with host fallback + `partial`/`skipped_unreadable` reporting; awaiting Hermes `cargo fmt`/`clippy`/`test` and OpenAPI/SDK regeneration.
- 2027-01-01: Phase 1a security hardening pass reinforced `rust-router`, `rust-skills`, `rust-best-practices`, `rust-core`, `coding-guidelines`, `rust-review`, `m05-type-driven`, `m06-error-handling`, `m07-concurrency`, `m09-domain`, `m13-domain-error`, `m15-anti-pattern`, `general-security`, `domain-web`, and `unsafe-checker` for SQLite `admin_sessions` / `admin_users` / `audit_events` (migration `0005_security_auth_audit.sql`), pure-Rust SHA-256/HMAC-SHA256/PBKDF2-HMAC-SHA256 (`crypto.rs`), session cookie auth (`/auth/login`, `/auth/logout`, `/auth/session`, `/auth/sessions/{id}/revoke`) with 12h absolute / 30m idle TTL and token rotation, session-bound `X-CSRF-Token` + `Origin` validation for cookie writes, RBAC middleware (`owner`/`operator`/`support`/`viewer`), in-memory per-(IP, username) login rate limiting (5 failures -> 15m lockout with `429` + `Retry-After`), expanded security headers (`Permissions-Policy`, conditional `Strict-Transport-Security`, `/auth/*` `Cache-Control: no-store`, merged CSP `frame-ancestors 'none'`), owner-only `GET /api/v1/audit` with OpenAPI annotations, and integration tests (`tests/security.rs`); awaiting Hermes `cargo fmt`/`clippy`/`test` and OpenAPI/SDK regeneration.
- 2027-01-01: Phase 2 per-node agent identity security pass reinforced `rust-router`, `rust-skills`, `rust-best-practices`, `rust-core`, `coding-guidelines`, `rust-review`, `m05-type-driven`, `m06-error-handling`, `m07-concurrency`, `m09-domain`, `m13-domain-error`, `m15-anti-pattern`, `general-security`, `domain-web`, `domain-cli`, and `unsafe-checker` for migration `0006_agent_node_credentials.sql` (SHA-256-only `secret_hash` storage), shared pure-Rust HMAC-SHA256 signing primitives (`crates/backplane-domain/src/agent_auth.rs`), owner-only `/api/v1/nodes/{id}/credentials*` endpoints (`GET`/`POST`/`POST /rotate`/`DELETE`) with `Permission::ManageNodeCredentials` and OpenAPI schemas, per-node HMAC middleware (`X-Backplane-Node`, `X-Backplane-Timestamp` ±60s, `X-Backplane-Nonce` in-memory replay cache >=120s TTL, `X-Backplane-Signature`) with opt-out legacy Bearer fallback (`BACKPLANE_ALLOW_LEGACY_AGENT_TOKEN`), strict `node_id` binding on `/api/v1/agents/heartbeat` and `/api/v1/agents/jobs/{job_id}/result`, `backplane-agent` per-node signing (`BACKPLANE_AGENT_SECRET` / `AGENT_SECRET`) with Bearer fallback, audit logging (`agent.credential.*`, `agent.auth.failure`), and integration tests (`tests/agent_identity.rs`, `tests/heartbeat.rs`); awaiting Hermes `cargo fmt`/`clippy`/`test` and OpenAPI/SDK regeneration.
