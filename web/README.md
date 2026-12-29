# Backplane Web Console

Svelte 5 + SvelteKit static SPA for the Backplane fleet console. The production build is embedded into the Rust control-plane binary with `rust-embed`; there is no Node server in production.

## Pages

- `/` — fleet operations overview with summary counters (nodes online/offline, total and managed instances, running/stopped and degraded/failed counts), fleet version drift alerts, searchable and filterable instances and nodes views (dense tables on desktop `md+`, stacked touch-friendly cards on mobile `< md`) showing runtime profile badges (`Headless`/`Desktop`), Hermes version, image, short digest with copy/tooltip, image creation time, desktop/computer-use readiness, and version drift warnings, Create Instance dialog (with `Headless`/`Desktop` profile selector and Desktop resource hints), managed lifecycle quick actions, and live job status tracking with ZIP artifact download.
- `/instances/[id]` — instance detail with a compact overview strip (host node, spec/revision/profile/version, endpoint/ports, freshness), Runtime & Desktop metadata panel (profile, Hermes version, image, copyable digest, image created time, desktop/computer-use readiness, version drift), lifecycle controls (`Start`, `Stop`, `Restart`, `Update Hermes` dialog, `Edit resources` dialog, and unified `Remove` dialog), live job status with admin-only ZIP download (`GET /api/v1/jobs/{id}/artifact`), read-only notices for externally discovered containers, host platform capabilities/limitations, and published ports (table on desktop, stacked cards on mobile).

## Mobile responsive layout

The console supports phone viewports (~360–430px wide) using Tailwind CSS responsive utilities without custom JS viewport listeners while preserving the desktop workbench layout:

- **Navigation shell:** on `< md`, the desktop sidebar collapses into a compact top bar with a localized hamburger button opening a slide-over `Sheet` navigation drawer (auto-closing on route change), brand link, quick `Fleet` link on detail pages, and language switcher.
- **Dashboard & detail views:** summary counters wrap into a 2-column grid on mobile; wide nodes, instances, and ports tables switch to stacked cards (`md:hidden`) with `>= 44px` touch targets; search/filter controls expand to full width; header and lifecycle action buttons wrap/stack cleanly.
- **Dialogs:** Create Instance, Update Hermes, Edit Resources, and Remove/Export dialogs clamp to `max-w-[calc(100vw-1rem)]` and `max-h-[calc(100dvh-1rem)]` with scrollable bodies and sticky footers that stack full-width buttons on small screens.

## Internationalization (i18n)

The console ships with a lightweight, dependency-free i18n layer under `src/lib/i18n/` supporting English (`en`) and Simplified Chinese (`zh-CN`):

- **Locale resolution & persistence:** reads `localStorage` key `backplane.locale` when valid; otherwise falls back to `navigator.language` (`zh*` -> `zh-CN`, all others -> `en`).
- **Live switching:** both desktop and mobile headers include the language switcher (`app/locale-switcher.svelte`) backed by reactive Svelte 5 `$state` runes (`src/lib/i18n/state.svelte.ts`) that updates all visible copy, removal mode descriptions and security warnings, form validation messages, API/artifact download error mappings, mobile navigation labels, and `document.documentElement.lang` immediately without reloading.
- **Type safety:** `src/lib/i18n/en.ts` defines the canonical `MessageKey` union and `src/lib/i18n/zh-CN.ts` is checked against `Record<MessageKey, string>`, so missing keys fail `svelte-check`.
- **Locale-aware formatting:** `src/lib/format.ts` formats numbers, byte capacities (consistent `B`/`KiB`/`MiB`/`GiB`/`TiB` units), timestamps, and relative times with `Intl.NumberFormat`, `Intl.DateTimeFormat`, and `Intl.RelativeTimeFormat`.

## Prerequisites

- Node.js 22 or newer
- pnpm
- The Rust control plane running locally for API data (see root [README](../README.md))

## Development

```bash
pnpm install
pnpm dev
```

Vite proxies `/api` and `/healthz` to `http://127.0.0.1:8080`. Keep the Rust side running with the environment variables documented in the root README.

## Checks and build

```bash
pnpm check     # svelte-kit sync + svelte-check
pnpm build     # static SPA output to web/build
```

From the repository root, use `bash scripts/check.sh` for the full Rust + web + API contract drift check, and `bash scripts/build-web.sh && cargo build --release -p backplane-control` to embed the latest build in the binary.

## API client contract

Rust types and handlers are the source of truth. The generated client lives in `src/lib/api/generated/` and is produced by `@hey-api/openapi-ts` with:

- `@hey-api/client-fetch`
- `@hey-api/typescript`
- `@hey-api/sdk`
- `@tanstack/svelte-query`

Regenerate with `bash scripts/gen-sdk.sh` from the repository root. Do not edit files under `src/lib/api/generated/` or hand-write fetch paths and response interfaces.

`src/lib/api/client.ts` configures the generated client for same-origin relative requests, maps `ApiErrorBody` error codes (including artifact download errors) to localized messages, and wraps `getJobArtifact` for authenticated blob downloads using `Content-Disposition` filenames; it is initialized once from the root layout.

## UI architecture

- `src/lib/components/ui/**` — vendored shadcn-svelte source (all 62 official components remain installed). Do not add business logic or page-specific styles here.
- `src/lib/components/app/**` — project wrappers (status badges, panels, fleet summary, locale switcher, data table, buttons, inputs, alerts, etc.).
- `src/lib/components/patterns/**` — composed workbench patterns such as the responsive app shell, fleet tables/cards, lifecycle dialogs (`create-instance-dialog.svelte`, `update-instance-dialog.svelte`, `edit-resources-dialog.svelte`, `remove-instance-dialog.svelte`), and job status panel with ZIP artifact download.
- `src/lib/state/active-job.svelte.ts` — reactive client state handing off succeeded `archive_instance` jobs when navigating from `/instances/[id]` back to `/` so the Download ZIP action remains immediately accessible.
- Business routes import only `app/**` and `patterns/**`, never `ui/**` directly.
- The temporary admin component catalog route was removed from the product UI; see [the component usage matrix](../docs/ui/component-usage.md) for the current inventory of all 62 vendored components and their active product usage.

Data rules:

- Server state uses generated `@tanstack/svelte-query` options and `createQuery`/`createMutation` from `@tanstack/svelte-query`.
- Tables use `@tanstack/svelte-table` v9 logic with shadcn-svelte `Table` markup.
- Forms use shadcn-svelte Form + Formsnap + Superforms.
- SvelteKit owns routing; do not add TanStack Router, React, or SSR/server load functions for app data.

## Theme and density

The console uses the shadcn-svelte `mira` style, neutral base, radius `0rem`; Tailwind CSS 4; SF Pro for Latin/digits with Noto Sans CJK SC/PingFang SC fallback. Keep the interface flat and dense (28–30px controls, 32–36px table rows, 13px body, 12px table/meta, 11px labels) with visible keyboard focus and validation feedback. Avoid decorative gradients, shadows, glass effects, and arbitrary call-site style tokens.

## Generated files and static assets

- `src/routes/+layout.ts` disables SSR and prerendering (`ssr = false`, `prerender = false`); `vite.config.ts` configures `@sveltejs/adapter-static` with `fallback: 'index.html'` and the dev proxy.
- `web/build/` is created by `pnpm build` and read by the Rust `rust-embed` macro at compile time. Rebuild the Rust control-plane binary after any web change.
- The root HTML embeds a SvelteKit bootstrap script; the Rust server computes a SHA-256 CSP hash for it from the embedded `index.html`. See `crates/backplane-control/src/static_assets.rs`.
