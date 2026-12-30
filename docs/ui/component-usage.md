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
- **Total vendored components**: **62** (all remain installed under `web/src/lib/components/ui/**`)
- **Product usage**: **25** `active-product`, **36** `installed-unused` (reserved for future phases), **1** `prohibited-by-policy` (`native-select`)
- **Admin catalog status**: Removed from the product UI (`/system/components` navigation, breadcrumbs, and route dependencies have been removed; vendored components remain installed for future phases)

## Boundary rules

1. `web/src/lib/components/ui/**` is vendored shadcn-svelte source and is never edited for business logic or page-specific styling.
2. Business routes (`web/src/routes/+layout.svelte`, `web/src/routes/+page.svelte`, `web/src/routes/instances/[id]/+page.svelte`) import only `$lib/components/app/*` and `$lib/components/patterns/*`.
3. Composed blocks in `web/src/lib/components/patterns/*` and thin wrappers in `web/src/lib/components/app/*` are the only authorized import sites for `$lib/components/ui/**`.
4. `native-select` remains vendored from `add --all`, but is **forbidden in business UI** per policy; business selectors use `app/select-filter.svelte`, `app/locale-switcher.svelte`, shadcn `Select`, or `Popover` + `Command`.

## Installed component inventory (62 vendored)

| # | Component | Installed path | App / Pattern wrapper | Primary product surface (Phase 1–2) | Status |
| --- | --- | --- | --- | --- | --- |
| 1 | `accordion` | `web/src/lib/components/ui/accordion` | — | Reserved for Phase 2+ settings/docs | `installed-unused` |
| 2 | `alert` | `web/src/lib/components/ui/alert` | `app/alert.svelte` | `/`, `/instances/[id]` (API errors, stale node warning, read-only notice, platform limitations) | `active-product` |
| 3 | `alert-dialog` | `web/src/lib/components/ui/alert-dialog` | — | Superseded by unified `patterns/remove-instance-dialog.svelte` (`dialog`); reserved | `installed-unused` |
| 4 | `aspect-ratio` | `web/src/lib/components/ui/aspect-ratio` | — | Reserved | `installed-unused` |
| 5 | `attachment` | `web/src/lib/components/ui/attachment` | — | Reserved for Phase 2+ bundles/artifacts | `installed-unused` |
| 6 | `avatar` | `web/src/lib/components/ui/avatar` | — | Reserved for Phase 3 user/org identity | `installed-unused` |
| 7 | `badge` | `web/src/lib/components/ui/badge` | `app/badge.svelte`, `app/status-badge.svelte` | Global shell, `/`, `/instances/[id]` | `active-product` |
| 8 | `breadcrumb` | `web/src/lib/components/ui/breadcrumb` | `patterns/app-shell.svelte` | Global topbar breadcrumb across all routes | `active-product` |
| 9 | `bubble` | `web/src/lib/components/ui/bubble` | — | Reserved | `installed-unused` |
| 10 | `button` | `web/src/lib/components/ui/button` | `app/button.svelte` | `/`, `/instances/[id]`, tables, dialogs, empty/error actions | `active-product` |
| 11 | `button-group` | `web/src/lib/components/ui/button-group` | — | Reserved | `installed-unused` |
| 12 | `calendar` | `web/src/lib/components/ui/calendar` | — | Reserved for Phase 2+ audit/backup scheduling | `installed-unused` |
| 13 | `card` | `web/src/lib/components/ui/card` | `app/panel.svelte` | `/`, `/instances/[id]` | `active-product` |
| 14 | `carousel` | `web/src/lib/components/ui/carousel` | — | Reserved | `installed-unused` |
| 15 | `chart` | `web/src/lib/components/ui/chart` | — | Reserved for Phase 2+ fleet telemetry | `installed-unused` |
| 16 | `checkbox` | `web/src/lib/components/ui/checkbox` | `patterns/remove-instance-dialog.svelte` | `/`, `/instances/[id]` (optional `delete_data` toggle in Archive & remove mode) | `active-product` |
| 17 | `code-block` | `web/src/lib/components/ui/code-block` | — | Reserved for Phase 2+ config/Quadlet inspection | `installed-unused` |
| 18 | `collapsible` | `web/src/lib/components/ui/collapsible` | — | Reserved | `installed-unused` |
| 19 | `command` | `web/src/lib/components/ui/command` | — | Reserved for Phase 2+ command palette & searchable comboboxes | `installed-unused` |
| 20 | `context-menu` | `web/src/lib/components/ui/context-menu` | — | Reserved | `installed-unused` |
| 21 | `dialog` | `web/src/lib/components/ui/dialog` | `patterns/create-instance-dialog.svelte`, `patterns/update-instance-dialog.svelte`, `patterns/edit-resources-dialog.svelte`, `patterns/remove-instance-dialog.svelte` | Global shell & `/instances/[id]` (create, update Hermes, edit resources, and remove/archive/export command sheets) | `active-product` |
| 22 | `drawer` | `web/src/lib/components/ui/drawer` | — | Reserved for mobile overlays | `installed-unused` |
| 23 | `dropdown-menu` | `web/src/lib/components/ui/dropdown-menu` | `patterns/instances-table.svelte` | `/` (managed instance row quick actions) | `active-product` |
| 24 | `empty` | `web/src/lib/components/ui/empty` | `app/empty-state.svelte` | `/`, `/instances/[id]` (empty nodes/instances, not-found/deleted instance, no ports) | `active-product` |
| 25 | `field` | `web/src/lib/components/ui/field` | `patterns/create-instance-dialog.svelte`, `patterns/remove-instance-dialog.svelte` | `/`, `/instances/[id]` (Superforms + Formsnap create-instance & remove/export fields, fieldset/legend, and errors) | `active-product` |
| 26 | `hover-card` | `web/src/lib/components/ui/hover-card` | — | Reserved | `installed-unused` |
| 27 | `input` | `web/src/lib/components/ui/input` | `app/input.svelte` | `/` (node & instance search filters, create-instance form) | `active-product` |
| 28 | `input-group` | `web/src/lib/components/ui/input-group` | — | Reserved | `installed-unused` |
| 29 | `input-otp` | `web/src/lib/components/ui/input-otp` | — | Reserved for Phase 3 enrollment/verification codes | `installed-unused` |
| 30 | `item` | `web/src/lib/components/ui/item` | — | Reserved | `installed-unused` |
| 31 | `kbd` | `web/src/lib/components/ui/kbd` | — | Reserved | `installed-unused` |
| 32 | `label` | `web/src/lib/components/ui/label` | Indirect via `Field.Label` in `patterns/create-instance-dialog.svelte` | `/` (create managed instance form labels) | `active-product` |
| 33 | `marker` | `web/src/lib/components/ui/marker` | — | Reserved for Phase 2+ timeline/audit dividers | `installed-unused` |
| 34 | `menubar` | `web/src/lib/components/ui/menubar` | — | Reserved | `installed-unused` |
| 35 | `message` | `web/src/lib/components/ui/message` | — | Reserved | `installed-unused` |
| 36 | `message-scroller` | `web/src/lib/components/ui/message-scroller` | — | Reserved for Phase 2+ streaming logs | `installed-unused` |
| 37 | `native-select` | `web/src/lib/components/ui/native-select` | — | Prohibited in business UI by policy | `prohibited-by-policy` |
| 38 | `navigation-menu` | `web/src/lib/components/ui/navigation-menu` | — | Reserved | `installed-unused` |
| 39 | `pagination` | `web/src/lib/components/ui/pagination` | — | Reserved for Phase 2+ paginated tables/audit | `installed-unused` |
| 40 | `popover` | `web/src/lib/components/ui/popover` | — | Reserved for Phase 2+ searchable comboboxes | `installed-unused` |
| 41 | `progress` | `web/src/lib/components/ui/progress` | `patterns/job-status-panel.svelte` | `/`, `/instances/[id]` (active lifecycle job progress indicator) | `active-product` |
| 42 | `questionnaire` | `web/src/lib/components/ui/questionnaire` | — | Reserved for Phase 3 onboarding wizards | `installed-unused` |
| 43 | `radio-group` | `web/src/lib/components/ui/radio-group` | `patterns/remove-instance-dialog.svelte` | `/`, `/instances/[id]` (removal/archive/export mode selector) | `active-product` |
| 44 | `range-calendar` | `web/src/lib/components/ui/range-calendar` | — | Reserved for Phase 3 audit/usage date ranges | `installed-unused` |
| 45 | `resizable` | `web/src/lib/components/ui/resizable` | — | Reserved for Phase 2+ split log/detail panes | `installed-unused` |
| 46 | `scroll-area` | `web/src/lib/components/ui/scroll-area` | — | Reserved for Phase 2+ log viewports | `installed-unused` |
| 47 | `select` | `web/src/lib/components/ui/select` | `app/select-filter.svelte`, `app/locale-switcher.svelte`, `patterns/create-instance-dialog.svelte` | Global shell (language switcher), `/` (node status filter, instance state & ownership filters, create-instance target node selector) | `active-product` |
| 48 | `separator` | `web/src/lib/components/ui/separator` | `app/separator.svelte`, `patterns/app-shell.svelte` | Global shell header | `active-product` |
| 49 | `sheet` | `web/src/lib/components/ui/sheet` | `patterns/app-shell.svelte` | Mobile navigation drawer (`< md`) and right-side Activity / Job Signal slide-over sheet across all routes | `active-product` |
| 50 | `sidebar` | `web/src/lib/components/ui/sidebar` | — | Superseded by 64px Signal Backplane left rail in `patterns/app-shell.svelte`; retained vendored | `installed-unused` |
| 51 | `skeleton` | `web/src/lib/components/ui/skeleton` | `app/skeleton.svelte` | `/`, `/instances/[id]` loading states | `active-product` |
| 52 | `slider` | `web/src/lib/components/ui/slider` | — | Reserved for Phase 2+ CPU/memory limit controls | `installed-unused` |
| 53 | `sonner` | `web/src/lib/components/ui/sonner` | `app/toaster.svelte` | Global `+layout.svelte` toast host | `active-product` |
| 54 | `spinner` | `web/src/lib/components/ui/spinner` | `app/spinner.svelte` | `/`, `/instances/[id]` refresh and job progress indicators | `active-product` |
| 55 | `switch` | `web/src/lib/components/ui/switch` | `patterns/create-instance-dialog.svelte` | `/` (optional resource limits & environment toggle) | `active-product` |
| 56 | `table` | `web/src/lib/components/ui/table` | `app/data-table.svelte` | `/` (Nodes table, Instances table), `/instances/[id]` (Ports table) | `active-product` |
| 57 | `tabs` | `web/src/lib/components/ui/tabs` | `app/tabs/*` | `/instances/[id]` (Overview / Host & Platform / Network & Ports) | `active-product` |
| 58 | `textarea` | `web/src/lib/components/ui/textarea` | `app/textarea.svelte`, `patterns/create-instance-dialog.svelte` | `/` (create-instance environment variables `KEY=VALUE` input) | `active-product` |
| 59 | `toggle` | `web/src/lib/components/ui/toggle` | — | Reserved | `installed-unused` |
| 60 | `toggle-group` | `web/src/lib/components/ui/toggle-group` | — | Reserved | `installed-unused` |
| 61 | `tooltip` | `web/src/lib/components/ui/tooltip` | `patterns/app-shell.svelte` | 64px desktop signal rail icon/status tooltips (`patterns/app-shell.svelte`) | `active-product` |
| 62 | `trace` | `web/src/lib/components/ui/trace` | — | Reserved for Phase 2+ job execution traces | `installed-unused` |

## Audit gates

1. Every component in `docs/ui/installed-components.json` (62 total) remains vendored under `web/src/lib/components/ui/**` and has an accurate row and status in the table above.
2. Zero business routes (`web/src/routes/+layout.svelte`, `web/src/routes/+page.svelte`, `web/src/routes/instances/[id]/+page.svelte`) import directly from `$lib/components/ui/**`.
3. Zero `<select>` tags exist in business routes, app wrappers, or business patterns; `native-select` is never imported in product code.
4. No product route, navigation link, or breadcrumb references the removed `/system/components` catalog.
