---
name: rust-sveltekit-single-binary
description: Use when packaging SvelteKit UI inside a Rust binary.
version: 1.0.0
author: Hermes Agent
license: MIT
metadata:
  hermes:
    tags:
      - rust
      - sveltekit
      - svelte
      - openapi
      - single-binary
    related_skills:
      - shadcn-dense-ui-theme
      - hermes-agent
---

# Rust + SvelteKit single-binary apps

## When to Use

Use when a product has a Rust API/control plane and a Svelte 5/SvelteKit console that must ship as one self-contained production executable, with generated TypeScript clients instead of hand-written fetch code. Also use when deciding how to embed a SvelteKit build into a Rust binary or how to wire an OpenAPI SDK into SvelteKit.

## Architecture

- Keep three boundaries: Rust domain/API (one source of truth), generated TypeScript SDK/query options, and a static SvelteKit SPA embedded into the Rust binary.
- Use `utoipa` + `utoipa-axum` to generate OpenAPI from Rust types and routes. Export it from a small bin target so the build pipeline can regenerate deterministically.
- Generate the client with `@hey-api/openapi-ts` using `@hey-api/client-fetch`, `@hey-api/typescript`, `@hey-api/sdk` and `@tanstack/svelte-query`. Never hand-edit the generated directory or write parallel response types.
- Keep the generated client's base URL relative so the production console and API share one origin; proxy `/api` to the Rust server in Vite development.

## Build order

1. Configure SvelteKit with `@sveltejs/adapter-static`, `fallback: 'index.html'`, and `ssr = false` plus `prerender = false` for app routes that call the API. SvelteKit owns routing; do not add TanStack Router or a separate Node runtime.
2. Wire TanStack Query through generated query options, TanStack Table through its Svelte 5 adapter, and forms through the project's chosen shadcn-svelte/Superforms stack. Keep `ui/**` vendor components behind `app/**` and `patterns/**` wrappers (see `shadcn-dense-ui-theme`).
3. Build the web app before compiling the Rust binary. `#[derive(RustEmbed)]` reads the static folder at compile time; if the folder is missing, add a tracked placeholder or run the web build script first.
4. Serve in this order: API routes, existing embedded asset, extensionless path -> `index.html`, path with an extension that is missing -> 404, unknown `/api/*` -> JSON 404 (never SPA HTML). Set `Content-Type` with `mime_guess`, immutable caching for hashed assets, no-cache for `index.html`, and basic security headers.
5. Add `scripts/check.sh` that runs fmt, clippy with `-D warnings`, tests, frontend check/build, regenerates OpenAPI and the SDK, and fails on `git diff` so contract drift cannot merge.

## Verification

- Run the built binary with the `web/` build directory temporarily moved away; `/`, a deep link, assets and `/api/v1/...` must still work from the embedded copy.
- Test SPA fallback and API 404 behavior explicitly: a missing `.js` file must return 404, not `index.html`.
- Regenerate OpenAPI and the TypeScript SDK twice; the second run must produce no diff.
- Check the generated query options actually drive the dashboard request; a generated folder with no imports is not adoption.

## Pitfalls

- `rust-embed` paths are resolved relative to the crate manifest, not the workspace root; verify the folder path from the crate that derives it.
- A SPA fallback route registered before API routes can swallow `/api/*`; mount API routes first and make the fallback extension-aware.
- `adapter-static` with `fallback` does not make server `load` functions or Node-only modules available in production; keep all runtime data access in the Rust API.
- If the Rust web layer validates the `Host` header, reverse-proxy public hostnames must be configured in its trusted hosts; a wildcard bind such as `0.0.0.0` may bypass that check, so do not mistake it for application-level host security.
- Generated Hey API names/paths can change between plugin versions; inspect the output after generation and import the generated exports rather than guessing names.
