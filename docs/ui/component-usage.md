# UI component usage matrix

## Bootstrap record

- **CLI**: `shadcn-svelte@1.8.2` (`pnpm dlx shadcn-svelte@latest add --all`)
- **Preset**: `b1D0dv84`
- **Style**: `mira`
- **Base color**: `neutral`
- **Radius**: `0rem` (square corners, flat 1px borders, no decorative shadows or glass effects)
- **CSS / Framework**: Tailwind CSS 4 + Svelte 5 + SvelteKit (`@sveltejs/adapter-static`, SPA fallback `index.html`)
- **Typography**: SF Pro (`SF Pro Text` / `SF Pro Display`) for Latin/digits with `Noto Sans CJK SC` / `PingFang SC` fallback (Inter font import removed)
- **Registry inventory source**: `docs/ui/installed-components.json`
- **Total installed components**: **62**
- **Catalog coverage**: **62 / 62** rendered interactively at `/system/components` with `id="component-<name>"` and `data-component="<name>"` wrappers

## Boundary rules

1. `web/src/lib/components/ui/**` is vendored shadcn-svelte source and is never edited for business logic or page-specific styling.
2. Business routes (`/`, `/instances/[id]`, root `+layout.svelte`) import only `$lib/components/app/*` and `$lib/components/patterns/*`.
3. `/system/components` is the admin design-system and regression catalog that imports and renders all 62 vendored components directly with local state and zero fake network mutations.
4. `native-select` is installed by `add --all` and verified in `/system/components#component-native-select`, but is **forbidden in business UI** per policy; business filters use `app/select-filter.svelte` (shadcn `Select`) or `Popover` + `Command`.

## Installed component inventory (62 / 62)

| # | Component | Installed path | App / Pattern wrapper | Primary product surface (Phase 1–2) | Catalog anchor | Status |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | `accordion` | `web/src/lib/components/ui/accordion` | — | Catalog (Phase 2+ settings/docs) | `/system/components#component-accordion` | `catalog-rendered` |
| 2 | `alert` | `web/src/lib/components/ui/alert` | `app/alert.svelte` | `/`, `/instances/[id]` (API errors, stale node warning, platform limitations) | `/system/components#component-alert` | `active-product` |
| 3 | `alert-dialog` | `web/src/lib/components/ui/alert-dialog` | `patterns/delete-instance-dialog.svelte` | `/`, `/instances/[id]` (managed instance delete confirmation) | `/system/components#component-alert-dialog` | `active-product` |
| 4 | `aspect-ratio` | `web/src/lib/components/ui/aspect-ratio` | — | Catalog | `/system/components#component-aspect-ratio` | `catalog-rendered` |
| 5 | `attachment` | `web/src/lib/components/ui/attachment` | — | Catalog (Phase 2+ bundles/artifacts) | `/system/components#component-attachment` | `catalog-rendered` |
| 6 | `avatar` | `web/src/lib/components/ui/avatar` | — | Catalog (Phase 3 user/org identity) | `/system/components#component-avatar` | `catalog-rendered` |
| 7 | `badge` | `web/src/lib/components/ui/badge` | `app/badge.svelte`, `app/status-badge.svelte` | Global shell, `/`, `/instances/[id]` | `/system/components#component-badge` | `active-product` |
| 8 | `breadcrumb` | `web/src/lib/components/ui/breadcrumb` | `patterns/app-shell.svelte` | Global topbar breadcrumb across all routes | `/system/components#component-breadcrumb` | `active-product` |
| 9 | `bubble` | `web/src/lib/components/ui/bubble` | — | Catalog | `/system/components#component-bubble` | `catalog-rendered` |
| 10 | `button` | `web/src/lib/components/ui/button` | `app/button.svelte` | `/`, `/instances/[id]`, tables, empty/error actions | `/system/components#component-button` | `active-product` |
| 11 | `button-group` | `web/src/lib/components/ui/button-group` | — | Catalog | `/system/components#component-button-group` | `catalog-rendered` |
| 12 | `calendar` | `web/src/lib/components/ui/calendar` | — | Catalog (Phase 2+ audit/backup scheduling) | `/system/components#component-calendar` | `catalog-rendered` |
| 13 | `card` | `web/src/lib/components/ui/card` | `app/panel.svelte` | `/`, `/instances/[id]` | `/system/components#component-card` | `active-product` |
| 14 | `carousel` | `web/src/lib/components/ui/carousel` | — | Catalog | `/system/components#component-carousel` | `catalog-rendered` |
| 15 | `chart` | `web/src/lib/components/ui/chart` | — | Catalog (`layerchart` `BarChart` + `Chart.Tooltip`; Phase 2+ fleet telemetry) | `/system/components#component-chart` | `catalog-rendered` |
| 16 | `checkbox` | `web/src/lib/components/ui/checkbox` | — | Catalog (Phase 2 forms/batch filters) | `/system/components#component-checkbox` | `catalog-rendered` |
| 17 | `code-block` | `web/src/lib/components/ui/code-block` | — | Catalog (Phase 2+ config/Quadlet inspection) | `/system/components#component-code-block` | `catalog-rendered` |
| 18 | `collapsible` | `web/src/lib/components/ui/collapsible` | — | Catalog | `/system/components#component-collapsible` | `catalog-rendered` |
| 19 | `command` | `web/src/lib/components/ui/command` | — | Catalog (Phase 2+ global command palette & comboboxes) | `/system/components#component-command` | `catalog-rendered` |
| 20 | `context-menu` | `web/src/lib/components/ui/context-menu` | — | Catalog | `/system/components#component-context-menu` | `catalog-rendered` |
| 21 | `dialog` | `web/src/lib/components/ui/dialog` | `patterns/create-instance-dialog.svelte` | `/` (create managed instance modal) | `/system/components#component-dialog` | `active-product` |
| 22 | `drawer` | `web/src/lib/components/ui/drawer` | — | Catalog (mobile overlays) | `/system/components#component-drawer` | `catalog-rendered` |
| 23 | `dropdown-menu` | `web/src/lib/components/ui/dropdown-menu` | `patterns/instances-table.svelte` | `/` (managed instance row quick actions) | `/system/components#component-dropdown-menu` | `active-product` |
| 24 | `empty` | `web/src/lib/components/ui/empty` | `app/empty-state.svelte` | `/`, `/instances/[id]` (empty nodes/instances, not-found/deleted instance, no ports) | `/system/components#component-empty` | `active-product` |
| 25 | `field` | `web/src/lib/components/ui/field` | `patterns/create-instance-dialog.svelte` | `/` (Superforms + Formsnap create-instance fields & errors) | `/system/components#component-field` | `active-product` |
| 26 | `hover-card` | `web/src/lib/components/ui/hover-card` | — | Catalog | `/system/components#component-hover-card` | `catalog-rendered` |
| 27 | `input` | `web/src/lib/components/ui/input` | `app/input.svelte` | `/` (node & instance search filters) | `/system/components#component-input` | `active-product` |
| 28 | `input-group` | `web/src/lib/components/ui/input-group` | — | Catalog | `/system/components#component-input-group` | `catalog-rendered` |
| 29 | `input-otp` | `web/src/lib/components/ui/input-otp` | — | Catalog (Phase 3 verification/enrollment codes) | `/system/components#component-input-otp` | `catalog-rendered` |
| 30 | `item` | `web/src/lib/components/ui/item` | — | Catalog | `/system/components#component-item` | `catalog-rendered` |
| 31 | `kbd` | `web/src/lib/components/ui/kbd` | — | Catalog | `/system/components#component-kbd` | `catalog-rendered` |
| 32 | `label` | `web/src/lib/components/ui/label` | Indirect via `Field.Label` in `patterns/create-instance-dialog.svelte` | `/` (create managed instance form labels) | `/system/components#component-label` | `active-product` |
| 33 | `marker` | `web/src/lib/components/ui/marker` | — | Catalog (Phase 2+ timeline/audit dividers) | `/system/components#component-marker` | `catalog-rendered` |
| 34 | `menubar` | `web/src/lib/components/ui/menubar` | — | Catalog | `/system/components#component-menubar` | `catalog-rendered` |
| 35 | `message` | `web/src/lib/components/ui/message` | — | Catalog | `/system/components#component-message` | `catalog-rendered` |
| 36 | `message-scroller` | `web/src/lib/components/ui/message-scroller` | — | Catalog (Phase 2+ streaming logs/transcripts) | `/system/components#component-message-scroller` | `catalog-rendered` |
| 37 | `native-select` | `web/src/lib/components/ui/native-select` | — | **Catalog only** (prohibited in business UI by policy) | `/system/components#component-native-select` | `catalog-only-policy` |
| 38 | `navigation-menu` | `web/src/lib/components/ui/navigation-menu` | — | Catalog | `/system/components#component-navigation-menu` | `catalog-rendered` |
| 39 | `pagination` | `web/src/lib/components/ui/pagination` | — | Catalog (Phase 2+ paginated tables/audit) | `/system/components#component-pagination` | `catalog-rendered` |
| 40 | `popover` | `web/src/lib/components/ui/popover` | — | Catalog (Phase 2+ searchable comboboxes) | `/system/components#component-popover` | `catalog-rendered` |
| 41 | `progress` | `web/src/lib/components/ui/progress` | `patterns/job-status-panel.svelte` | `/`, `/instances/[id]` (active lifecycle job progress indicator) | `/system/components#component-progress` | `active-product` |
| 42 | `questionnaire` | `web/src/lib/components/ui/questionnaire` | — | Catalog (Phase 3 onboarding wizards) | `/system/components#component-questionnaire` | `catalog-rendered` |
| 43 | `radio-group` | `web/src/lib/components/ui/radio-group` | — | Catalog (Phase 2+ policy/mode selectors) | `/system/components#component-radio-group` | `catalog-rendered` |
| 44 | `range-calendar` | `web/src/lib/components/ui/range-calendar` | — | Catalog (Phase 3 audit/usage date ranges) | `/system/components#component-range-calendar` | `catalog-rendered` |
| 45 | `resizable` | `web/src/lib/components/ui/resizable` | — | Catalog (Phase 2+ split log/detail panes) | `/system/components#component-resizable` | `catalog-rendered` |
| 46 | `scroll-area` | `web/src/lib/components/ui/scroll-area` | — | Catalog (Phase 2+ log viewports) | `/system/components#component-scroll-area` | `catalog-rendered` |
| 47 | `select` | `web/src/lib/components/ui/select` | `app/select-filter.svelte`, `patterns/create-instance-dialog.svelte` | `/` (node status filter, instance state filter, create-instance target node selector) | `/system/components#component-select` | `active-product` |
| 48 | `separator` | `web/src/lib/components/ui/separator` | `app/separator.svelte`, `patterns/app-shell.svelte` | Global shell header | `/system/components#component-separator` | `active-product` |
| 49 | `sheet` | `web/src/lib/components/ui/sheet` | Indirect via `Sidebar` on mobile | Mobile sidebar drawer (`patterns/app-shell.svelte`) | `/system/components#component-sheet` | `active-product` |
| 50 | `sidebar` | `web/src/lib/components/ui/sidebar` | `patterns/app-shell.svelte` | Global navigation rail across all routes | `/system/components#component-sidebar` | `active-product` |
| 51 | `skeleton` | `web/src/lib/components/ui/skeleton` | `app/skeleton.svelte` | `/`, `/instances/[id]` loading states | `/system/components#component-skeleton` | `active-product` |
| 52 | `slider` | `web/src/lib/components/ui/slider` | — | Catalog (Phase 2+ CPU/memory limit controls) | `/system/components#component-slider` | `catalog-rendered` |
| 53 | `sonner` | `web/src/lib/components/ui/sonner` | `app/toaster.svelte` | Global `+layout.svelte` toast host | `/system/components#component-sonner` | `active-product` |
| 54 | `spinner` | `web/src/lib/components/ui/spinner` | `app/spinner.svelte` | `/`, `/instances/[id]` refresh indicator | `/system/components#component-spinner` | `active-product` |
| 55 | `switch` | `web/src/lib/components/ui/switch` | `patterns/create-instance-dialog.svelte` | `/` (optional resource limits & environment toggle) | `/system/components#component-switch` | `active-product` |
| 56 | `table` | `web/src/lib/components/ui/table` | `app/data-table.svelte` | `/` (Nodes table, Instances table), `/instances/[id]` (Ports table) | `/system/components#component-table` | `active-product` |
| 57 | `tabs` | `web/src/lib/components/ui/tabs` | `app/tabs/*` | `/instances/[id]` (Overview / Host & Platform / Network & Ports) | `/system/components#component-tabs` | `active-product` |
| 58 | `textarea` | `web/src/lib/components/ui/textarea` | `app/textarea.svelte`, `patterns/create-instance-dialog.svelte` | `/` (create-instance environment variables `KEY=VALUE` input) | `/system/components#component-textarea` | `active-product` |
| 59 | `toggle` | `web/src/lib/components/ui/toggle` | — | Catalog | `/system/components#component-toggle` | `catalog-rendered` |
| 60 | `toggle-group` | `web/src/lib/components/ui/toggle-group` | — | Catalog | `/system/components#component-toggle-group` | `catalog-rendered` |
| 61 | `tooltip` | `web/src/lib/components/ui/tooltip` | Indirect via `Sidebar.Provider` / `Sidebar.MenuButton` | Collapsed sidebar icon tooltips (`patterns/app-shell.svelte`) | `/system/components#component-tooltip` | `active-product` |
| 62 | `trace` | `web/src/lib/components/ui/trace` | — | Catalog (Phase 2+ job execution traces) | `/system/components#component-trace` | `catalog-rendered` |

## Audit gates

1. Every component in `docs/ui/installed-components.json` (62 total) has a matching row above and a dedicated `[data-component="<name>"]` example on `/system/components`.
2. Zero business routes (`web/src/routes/+layout.svelte`, `web/src/routes/+page.svelte`, `web/src/routes/instances/[id]/+page.svelte`) import directly from `$lib/components/ui/**`.
3. Zero `<select>` tags exist in business routes or business patterns; `native-select` is restricted strictly to `/system/components`.
4. All 62 components render with local state and required providers without relying on unimplemented APIs or fake network calls.
