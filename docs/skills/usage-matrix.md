# Rust skill usage matrix

Snapshot: 2026-12-29. Total **51** Rust skills in `docs/skills/rust/`.

Status values: `planned` (not yet exercised), `applied` (rules applied to code/review with evidence), `triggered` (consulted for a specific event, e.g. compiler/LSP), `N/A` (checked and explicitly not applicable; include reason and re-trigger condition).

The matrix is a phase gate: before a phase is accepted, every row is updated. No row is deleted.

## Always-on core and review

- [ ] `rust-router` — route every Rust design/error/code question through the three-layer router. Phase 1 gate.
- [ ] `rust-skills` — 268-rule category index; scan task categories and cite rule ids in review. Phase 1 gate.
- [ ] `rust-best-practices` — idiomatic API, error, async, docs and Cargo practices. Phase 1 gate.
- [ ] `rust-core` — core implementation checklist. Phase 1 gate.
- [ ] `coding-guidelines` — naming, formatting, clippy/rustfmt conventions. Phase 1 gate.
- [ ] `rust-review` — prioritized review report for each Rust slice before acceptance. Phase 1 gate.
- [ ] `m15-anti-pattern` — anti-pattern scan during review. Phase 1 gate.
- [ ] `general-security` — secret/unsafe audit of Rust code and repo. Phase 1 gate.
- [ ] `general-debug` — systematic logic-error isolation when tests fail. Phase 1 as needed.
- [ ] `general-syntax` — compiler/syntax error triage. Phase 1 as needed.
- [ ] `lint-hunter` — clippy/compiler error tracing. Phase 1 as needed.

## Language mechanics (m01–m14)

- [ ] `m01-ownership` — ownership/borrow/lifetime decisions in domain and agent code. Phase 1.
- [ ] `m02-resource` — Box/Rc/Arc/Weak and heap ownership choices. Phase 1.
- [ ] `m03-mutability` — interior mutability and borrow conflicts. Phase 1.
- [ ] `m04-zero-cost` — generics/traits/static vs dynamic dispatch for store and clients. Phase 1.
- [ ] `m05-type-driven` — newtypes/type-state/illegal-state prevention in IDs, paths, resource specs. Phase 1.
- [ ] `m06-error-handling` — Result/Option, thiserror/anyhow boundaries, no panic on runtime data. Phase 1.
- [ ] `m07-concurrency` — tokio tasks, Send/Sync, locks, cancellation in control plane and agent. Phase 1.
- [ ] `m09-domain` — aggregates, invariants, value objects for Node/Instance/DesiredState. Phase 1.
- [ ] `m10-performance` — allocation, cache and hot-path reviews; baseline budgets. Phase 1 budget, Phase 2 benchmark.
- [ ] `m11-ecosystem` — crate selection, features, workspace dependency policy. Phase 1.
- [ ] `m12-lifecycle` — connection pools, cleanup, RAII guards, graceful shutdown. Phase 1.
- [ ] `m13-domain-error` — error hierarchy, retry/backoff/transient vs permanent classification. Phase 1.
- [ ] `m14-mental-model` — document ownership/concurrency mental model for maintainers. Phase 1 docs.

## Domain and application

- [ ] `domain-web` — axum/HTTP/API/auth/middleware/WebSocket design. Phase 1.
- [ ] `domain-cloud-native` — agent/container/observability/deployment design. Phase 1.
- [ ] `domain-cli` — `backplane-agent` CLI flags, config, signals and exit codes. Phase 1.
- [ ] `domain-embedded` — N/A for Phase 1 server/agent; explicit check for no `no_std`/embedded assumptions.
- [ ] `domain-fintech` — N/A for Phase 1 (no money/decimal ledger); re-check when billing arrives.
- [ ] `domain-iot` — N/A for Phase 1 (no MQTT/sensor edge); re-check if edge devices join.
- [ ] `domain-ml` — N/A for Phase 1 (no model inference in Backplane); re-check for future agent analytics.

## Safety, testing and tooling

- [ ] `unsafe-checker` — every phase: verify no unsafe/FFI or review any unsafe introduced. Phase 1 audit.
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

- [ ] `rust-sveltekit-single-binary` — packaging the SvelteKit build in the Rust binary, OpenAPI/SDK generation, embed fallback and drift checks. Phase 1 gate (not one of the 51 Rust skills; vendored separately).
- [x] `shadcn-dense-ui-theme` — dense UI, shadcn-svelte boundaries, all-component inventory requirement. Imported 2026-12-29.

## Phase log

- 2026-12-29: snapshot imported; 51 Rust skills linked; no phase accepted yet.
