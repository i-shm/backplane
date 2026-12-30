# Backplane Web Console

Svelte 5 + SvelteKit static SPA for the Backplane fleet console, designed in the **Signal Backplane** hardware-bus visual language. The production build is embedded into the Rust control-plane binary with `rust-embed`; there is no Node server in production.

## Design direction: Signal Backplane

- **Surface & color tokens:** Dark-primary matte near-black graphite (`#080A0B`) background, `#0E1113` panels/rails, `#1E2524` 1px hairline borders, `#E7ECE8` primary ink, `#75817B` secondary ink; acid signal green (`#C8FF3D`) for online/selected/primary signal states, amber (`#FFB020`) for warnings/degraded/drift, red (`#FF4D4D`) for danger/offline/failed, and restrained cyan (`#4CE6F2`) for Desktop / Computer-Use accents. A light-graphite theme mode is also available from the shell rail/drawer toggle (`localStorage` key `backplane.theme`).
- **Geometry & typography:** Flat, shadowless, square-cornered (`0rem`) 1px wireframe panels without decorative gradients, glassmorphism, or glow blobs. Monospace (`SF Mono` / `JetBrains Mono` fallback) for technical labels, slot tags (`NODE 01`, `PORT 19122`, `PROFILE DESKTOP`), digests, and counters; `SF Pro` with `Noto Sans CJK SC` / `PingFang SC` fallback for prose.
- **Signature bus motif:** Nodes render as interactive hardware **Bus Rails** (`NODE 01`, `NODE 02`, ...); instances render as docked **Modules** with live status LED dots (`bp-led-pulse`, disabled under `prefers-reduced-motion`). Selecting or hovering an instance lights up a 1px acid-green **Signal Trace** linking its host node rail to the docked module.

## Pages & shell

- **App shell (`patterns/app-shell.svelte`):**
  - **Desktop (`md+`):** 64px left signal rail with geometric Backplane mark + live status LED, `Fleet` and `Activity` navigation (with tooltips), compact `EN`/`中` language switcher, dark/light theme toggle, and phase/status readout; sticky top command bar with `BACKPLANE` wordmark, breadcrumb, live system status ticker, global fleet search input, and primary `Create Instance` command button.
  - **Activity sheet:** Right slide-over `Sheet` showing active tracked jobs and recent managed-instance job references (`last_job_id`) with inline `JobStatusPanel` inspection and ZIP artifact download.
- **`/` (Fleet):**
  - **System Bus Header (`app/fleet-summary.svelte`):** Replaces generic KPI cards with a hardware telemetry header showing large `NODES ONLINE`, `INSTANCES RUNNING`, and `ATTENTION` counters, hairline scale ticks, snapshot freshness, and refresh control.
  - **Node Bus Rail (`patterns/nodes-table.svelte`):** Interactive host bus rails showing slot ID (`NODE 01`), live LED, status/tier badges, CPU/RAM/disk capacity, OS/arch/runtime version, docked module counts, and heartbeat freshness (or stale `>30s` alert). Clicking a node toggles node-scoped filtering on the Instance Bus; hovering/pinning an instance illuminates its hosting node rail.
  - **Instance Bus (`patterns/instances-table.svelte`):** Dense bus-docked TanStack Table rows on desktop (`md+`) and touch-friendly module strips on mobile (`< md`), with attention-first sorting (`failed`/`degraded`/`unhealthy`/offline host/version drift raised to the top with a 2px rail marker and `ATTN` tag), live node-to-module **Signal Trace** bar, runtime profile (`Headless`/`Desktop`), Hermes version, drift warnings, copyable short image digest, image creation time, desktop/computer-use status, port/URL tags, and managed lifecycle quick actions (`Start`, `Stop`, `Restart`, `Remove`).
- **`/instances/[id]` (Instance Detail — Device Panel):**
  - Device faceplate with large instance name, live pulsing LED, bus path (`NODE 01 // PORT 19122`), and status badges; 5-bay **Spec Rail** (Host Rail, Profile/Version/Revision, Copyable Image Digest/Created, Port/Endpoint, Resources/Sync); dedicated **Desktop & Computer-Use Readout** panel; **Action Command Bar** (`Start`, `Stop`, `Restart`, `Update Hermes`, `Edit resources`, `Remove`, or read-only lock notice for discovered containers); 4-stage **Job Execution Timeline** (`QUEUED` -> `CLAIMED` -> `EXECUTING` -> `COMPLETE`/`FAILED`) with admin-only ZIP artifact download; and tabbed metadata, Host & Platform capabilities/limitations, and Network & Ports views.
- **Command sheets (Lifecycle dialogs):**
  - `Create Instance`, `Update Hermes`, `Edit Resources`, and unified `Remove / Archive / Export` dialogs styled as flat Signal Backplane command sheets (`CMD // ...`) backed by Formsnap + Superforms + Zod 4 validation, idempotency keys, typed-name confirmation for permanent deletion, and archive `delete_data` warnings.

## Mobile responsive layout

The console supports phone viewports (~360–430px wide) using Tailwind CSS responsive utilities with zero horizontal overflow:

- **Mobile shell (`< md`):** Desktop 64px left rail is hidden; a compact top brand bar displays `BACKPLANE` + live LED, compact language switcher, and quick `+ New` action. A fixed bottom navigation bar provides `>= 44px` touch targets for `Fleet`, `Activity`, `New`, and `Menu` (opening a slide-over `Sheet` drawer with navigation, language switcher, theme switcher, and bus status).
- **Responsive data views:** System Bus bays, Node Bus Rails, Instance Bus module strips, Device Spec Rail, and Ports stack cleanly on small viewports with `>= 44px` touch targets; search and filters expand to full width.
- **Command sheets:** All dialogs clamp to `max-w-[calc(100vw-1rem)]` and `max-h-[calc(100dvh-1rem)]` with scrollable bodies and sticky footers that stack full-width buttons on small screens.

## Internationalization (i18n)

The console ships with a lightweight, dependency-free i18n layer under `src/lib/i18n/` supporting English (`en`) and Simplified Chinese (`zh-CN`):

- **Locale resolution & persistence:** reads `localStorage` key `backplane.locale` when valid; otherwise falls back to `navigator.language` (`zh*` -> `zh-CN`, all others -> `en`).
- **Live switching:** both the desktop 64px rail and mobile header/drawer include the language switcher (`app/locale-switcher.svelte`) backed by reactive Svelte 5 `$state` runes (`src/lib/i18n/state.svelte.ts`) that updates all visible copy, bus labels, removal mode descriptions and security warnings, form validation messages, API/artifact download error mappings, and `document.documentElement.lang` immediately without reloading.
- **Type safety:** `src/lib/i18n/en.ts` defines the canonical `MessageKey` union and `src/lib/i18n/zh-CN.ts` is checked against `Record<MessageKey, string>`, so missing keys fail `svelte-check`.
- **Locale-aware formatting:** `src/lib/format.ts` formats numbers, byte capacities (`B`/`KiB`/`MiB`/`GiB`/`TiB`), timestamps, relative times, hardware node slots, and primary port tags.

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
- `src/lib/components/app/**` — project wrappers (`status-led`, `status-badge`, `badge`, `panel`, `fleet-summary` System Bus header, `locale-switcher`, `data-table`, `metadata-grid`, `copy-digest`, `button`, `input`, `textarea`, `select-filter`, `alert`, `empty-state`, `skeleton`, `spinner`, `toaster`, `tabs/*`).
- `src/lib/components/patterns/**` — composed Signal Backplane patterns (`app-shell.svelte`, `nodes-table.svelte` Node Bus Rail, `instances-table.svelte` Instance Bus, `instance-actions-bar.svelte`, `job-status-panel.svelte`, and lifecycle command sheets: `create-instance-dialog.svelte`, `update-instance-dialog.svelte`, `edit-resources-dialog.svelte`, `remove-instance-dialog.svelte`).
- `src/lib/state/` — reactive Svelte 5 client state modules: `active-job.svelte.ts` (active job handoff across routes), `fleet-ui.svelte.ts` (top bar search, node bus filter, instance signal trace focus, Activity & Create sheet state), and `theme.svelte.ts` (dark-primary / light-graphite theme persistence).
- Business routes import only `app/**` and `patterns/**`, never `ui/**` directly.
- See [the component usage matrix](../docs/ui/component-usage.md) for the full inventory of all 62 vendored components and their active product usage.

Data rules:

- Server state uses generated `@tanstack/svelte-query` options and `createQuery`/`createMutation` from `@tanstack/svelte-query`.
- Tables use `@tanstack/svelte-table` v9 logic with shadcn-svelte `Table` markup.
- Forms use shadcn-svelte Form + Formsnap + Superforms.
- SvelteKit owns routing; do not add TanStack Router, React, or SSR/server load functions for app data.

## Generated files and static assets

- `src/routes/+layout.ts` disables SSR and prerendering (`ssr = false`, `prerender = false`); `vite.config.ts` configures `@sveltejs/adapter-static` with `fallback: 'index.html'` and the dev proxy.
- `web/build/` is created by `pnpm build` and read by the Rust `rust-embed` macro at compile time. Rebuild the Rust control-plane binary after any web change.
- The root HTML embeds a SvelteKit bootstrap script; the Rust server computes a SHA-256 CSP hash for it from the embedded `index.html`. See `crates/backplane-control/src/static_assets.rs`.
