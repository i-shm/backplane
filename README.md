# Backplane

Hermes Agent fleet management product: one control plane, one node agent per machine, and a dense minimal web console.

This repository is at the **planning and skill-bootstrap stage**. Application code has not started yet.

## Documents

- [Product and architecture spec](docs/specs/backplane-product-spec.md)
- [Platform abstraction and OS tiers (ADR 0002)](docs/adr/0002-platform-abstraction.md)
- [Phase 1 implementation plan](docs/superpowers/plans/2026-12-29-backplane-phase-1-foundation.md)
- [Agent constraints](AGENTS.md)
- [Skill inventory](docs/skills/README.md)
- [Skill usage matrix](docs/skills/usage-matrix.md)
- [UI component usage plan](docs/ui/component-usage.md)

## Naming

The product/project name is **Backplane**: the shared structure that connects multiple independent modules. It replaces the rejected working name Talaria.

## Stack

- Rust: control plane (`axum`, `tokio`, `sqlx`, SQLite) and node agent (static binary, Podman REST over Unix socket, systemd D-Bus).
- OpenAPI generated from Rust (`utoipa`), then TypeScript SDK and TanStack Query options generated with `@hey-api/openapi-ts`.
- Svelte 5 + SvelteKit with `@sveltejs/adapter-static`; all official shadcn-svelte components installed and tracked for real use; TanStack Query/Table/Virtual; Superforms/Formsnap for forms.
- Single executable: SvelteKit static build is embedded in the Rust control-plane binary with `rust-embed`; no Node runtime in production.

## First milestone

Phase 1 builds the repository foundation and a read-only vertical slice: control plane API + SQLite, node agent discovery/heartbeat, generated SDK, SvelteKit dashboard embedded into one binary, and an internal component catalog covering every installed shadcn-svelte component.

Implementation is dispatched to Google Antigravity CLI (`agy`, model `gemini-4-neon-high`) after the plan is reviewed. Hermes performs independent build/test/browser verification.
