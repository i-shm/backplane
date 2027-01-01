# Documentation

Backplane documentation is split by purpose. Start with the root [README](../README.md) for the product overview and quick start.

## Reading order

1. [README](../README.md) — what Backplane is, current scope, architecture, quick start, verification.
2. [Product and architecture spec](specs/backplane-product-spec.md) — product boundaries, roles, system architecture, domain model, networking, security, and delivery phases.
3. [Platform abstraction and OS tiers (ADR 0002)](adr/0002-platform-abstraction.md) — the `backplane-platform` contract, Tier 1/Tier 2 support matrix, capability negotiations, and per-OS adapters.
4. [Phase 2 lifecycle plan](superpowers/plans/2026-12-29-backplane-phase-2-lifecycle.md) — managed instance lifecycle, jobs, and agent result flow.
5. [Phase 1 implementation plan](superpowers/plans/2026-12-29-backplane-phase-1-foundation.md) — task-by-task implementation scope and acceptance criteria for the read-only foundation.
6. [Security architecture (Phase 1a)](security.md) — admin sessions, cookies, CSRF/Origin protection, RBAC roles, login rate limiting, security headers, and audit logging.
7. [Deployment guide](deployment.md) — production/systemd deployment layout, environment variables, verification, CSP notes, and rollback.

## Reference and registers

- [UI component usage matrix](ui/component-usage.md) — installed shadcn-svelte components, wrapper boundaries, product usage, and inventory status.
- [Installed component inventory](ui/installed-components.json) — machine-readable list of the 62 installed components and their files.
- [Skills overview](skills/README.md) — project skill snapshots and usage rules.
- [Rust skill usage matrix](skills/usage-matrix.md) — phase gate for all Rust skills.
- [Agent constraints](../AGENTS.md) — coding-agent contract for stack boundaries, UI rules, skills, and verification.
- [Frontend guide](../web/README.md) — SvelteKit development, generated API client, component rules, and build commands.

## Documentation rules

- Keep the root README stable and concise; move details into the documents above.
- Update the product spec and ADR first when architecture or platform support changes.
- Update the Phase 1 plan only for historical context; new work gets a new plan or spec section.
- Update `ui/component-usage.md` and `ui/installed-components.json` whenever the shadcn-svelte registry inventory changes.
- Update `skills/usage-matrix.md` at the end of every implementation phase; mark `applied`, `triggered`, or `N/A` with a reason.
- Keep credentials, tokens, host-specific secrets, and `.env*` files out of documentation and Git.
- Generated API artifacts (`openapi.json`, `web/src/lib/api/generated/`) are owned by `scripts/gen-sdk.sh`; document how to regenerate them instead of copying fragments by hand.
