# Project skills

This directory vendors the skills that coding agents must consult while working on Backplane. `.agents/skills/<name>` contains relative symlinks to the corresponding skill directory so Antigravity CLI and other agents can discover them as project skills.

## Sources (snapshot 2026-12-29)

- `docs/skills/rust/` — all 51 skills from `~/.hermes/skills/rust/` (Rust core, m01–m15, domain, general, LSP, fuzz, unsafe, internal support).
- `docs/skills/shadcn-dense-ui-theme/` — the user's dense shadcn-svelte workbench rules.
- `docs/skills/rust-sveltekit-single-binary/` — packaging SvelteKit UI into a Rust binary (utoipa/OpenAPI/Hey API/rust-embed), from `~/.hermes/skills/software-development/`.
- `docs/skills/superpowers/` — process skills copied from `~/.hermes/plugins/superpowers/skills/` (TDD, debugging, plans, verification, code review).

## Rules

1. These files are vendored references. Do not edit skill source to make a project failure disappear; fix the product code, or update the snapshot deliberately.
2. Before Rust work, read `rust-router`, `rust-skills`, `rust-best-practices`, `rust-core`, `coding-guidelines` and `rust-review`; load focused `m*`, domain and tooling skills as the task requires.
3. `docs/skills/usage-matrix.md` is the phase ledger for all 51 Rust skills. Update it after every implementation phase: `applied`, `triggered`, or `N/A` with a concrete reason. Do not claim usage that did not happen.
4. Skills in `docs/skills/rust/` that do not fit Backplane (for example embedded/no_std, IoT, ML) stay installed and appear in the matrix as explicit `N/A` checks; they are not silently deleted.

## Refresh

Copy changed skill directories from `~/.hermes/skills/rust/` and `~/.hermes/skills/software-development/shadcn-dense-ui-theme/` into `docs/skills/`, then re-run the symlink loop in `scripts/sync-skills.sh` (added in Phase 1). Record the snapshot date in this file.
