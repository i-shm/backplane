# Backplane agent constraints

This file is the contract for coding agents working in this repository. Read the spec and the active plan before changing code.

## Product

Backplane manages Hermes Agent instances across machines: node enrollment, instance lifecycle, domains/ingress, config/skills, backups, and permissions. The control plane never proxies user chat traffic. One container is one tenant boundary; one Hermes instance has one owner.

## Stack and boundaries

- Control plane and node agent are Rust. Do not introduce Go, Python, Node, JVM, PostgreSQL or Redis into the Phase 1 runtime; use SQLite with migrations. PostgreSQL must stay behind the store boundary for a later phase.
- The node agent talks to Podman through the Podman REST API over a Unix socket, and to systemd through D-Bus. Do not build the agent around arbitrary shell commands or string-concatenated `sh -c`.
- The browser console is Svelte 5 + SvelteKit with `@sveltejs/adapter-static`. Production is a static build embedded in the control-plane binary. Do not add an SSR Node server or a second runtime.
- One API contract: Rust domain/API types -> `utoipa` OpenAPI -> `@hey-api/openapi-ts` TypeScript SDK and TanStack Query options. Never hand-write fetch paths, request/response interfaces or duplicate enums in `web/`.
- Use `@tanstack/svelte-query`, `@tanstack/svelte-table` and `@tanstack/svelte-virtual`. Use shadcn-svelte Form (`Form.*`, Formsnap + Superforms) for forms; do not introduce TanStack Form or TanStack Router.
- `@hey-api/openapi-ts` config must include `@hey-api/client-fetch`, `@hey-api/typescript`, `@hey-api/sdk` and `@tanstack/svelte-query`.
- SQLite is accessed only by `backplane-control`; the frontend never opens SQLite.

## UI contract

- The UI layer is **shadcn-svelte**, preset direction **Mira + Neutral + Radius 0**, Tailwind CSS 4, Svelte 5, Lucide icons.
- Install **every** official shadcn-svelte component with `pnpm dlx shadcn-svelte@latest add --all` (including chart) at frontend bootstrap. Record the real registry inventory and every component's usage in `docs/ui/component-usage.md`.
- `$lib/components/ui/**` is vendored shadcn-svelte source. Do not put project-specific business logic, labels, sizes or visual overrides there. Wrap project primitives in `$lib/components/app/*`, composed blocks in `$lib/components/patterns/*`; business routes import only app/patterns.
- Every installed component must be reachable in a real product surface or the admin-only `/system/components` catalog. Do not create fake marketing pages to satisfy the list; do not silently ignore a component. If a component has no natural location, report it and record the decision.
- Flat, neutral, compact workbench: square corners, 1px borders, no decorative shadows, gradients, glassmorphism or translucent cards. Density: 28–30px controls, 32–36px table rows, 13px body, 12px table/meta, 11px labels. Keep keyboard focus and validation feedback visible.
- No native `<select>` in business UI. Use shadcn `Select` for short bounded lists and shadcn `Popover` + `Command` for searchable/large lists.
- Visual overrides stay in the shared theme/wrappers; business pages use layout utilities and shared variants. Do not use arbitrary colors, radii, shadows or font sizes at call sites.
- Typography: SF Pro for Latin/digits, Noto Sans CJK SC for Chinese fallback.

## Rust skills (mandatory)

All 51 Rust skills from the Hermes `rust` skill set are vendored under `docs/skills/rust/` and linked into `.agents/skills/`. Before writing Rust code, read at minimum:

- `rust-router`, `rust-skills`, `rust-best-practices`, `rust-core`, `coding-guidelines`, `rust-review`
- relevant focused skills (`m01`–`m15`, `domain-web`, `domain-cloud-native`, `domain-cli`, `general-*`, `lint-hunter`, `unsafe-checker`, `cargo-fuzz`, LSP helper skills)

Every phase must update `docs/skills/usage-matrix.md`: each Rust skill has a status (`applied`, `triggered`, `N/A` with reason). Do not claim a skill was used when it was not. All 51 are installed; no skill may be silently omitted.

## Process and verification

- Follow TDD for behavior: write the failing test, implement, rerun. Do not use `unwrap()`/`expect()` on runtime data in production paths; return structured errors.
- All public Rust items have doc comments and `#[must_use]` where appropriate. Run `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` before declaring done (the dispatch brief may reserve running them for Hermes; still write the tests).
- Every generated artifact (OpenAPI JSON, TS SDK, query options) must be reproducible. CI/check script regenerates and fails on drift.
- No secrets, credentials, tokens or `.env*` files in the repository or in prompts. Never read real patient/business data for fixtures.
- When dispatched through `agy`: modify only this repository, do not run shell commands unless the brief explicitly allows them, read the brief and plan completely, and leave git operations to Hermes.

## Current phase

Phase 1: foundation and read-only fleet vertical slice. See `docs/superpowers/plans/2026-12-29-backplane-phase-1-foundation.md`. Do not implement Phase 2+ features (mutations, jobs, billing, multi-tenant SSO) in this phase.
