# UI component usage plan

Frontend bootstrap requirement: install **every** official shadcn-svelte component with `pnpm dlx shadcn-svelte@latest add --all` (including chart), using preset direction **Mira + Neutral + Radius 0**, Tailwind CSS 4, Svelte 5. Record the exact CLI version, registry inventory and exit status in this file after bootstrap.

Every installed component must be used in a real product surface or in the admin-only `/system/components` catalog. The catalog is a real internal design-system/regression page, not a fake marketing page. Business routes should still use components where they naturally fit.

## Planned primary surfaces

- Dashboard `/`: fleet summary, node table, instance table, task/status indicators.
- Instance detail `/instances/[id]`: header actions, tabs (overview/config/history), status badges, metadata, destructive confirmation.
- `/system/components`: full component catalog, one interactive example per installed component and state variant.
- Global shell: sidebar/navigation, breadcrumb, command palette, user menu, mobile sheet, toasts.
- Forms: create/schedule/settings forms using shadcn Form + Formsnap + Superforms.

## Component families (reconcile against real `add --all` output)

- Foundation: Button, Button Group, Input, Textarea, Label, Field, Input Group, Input OTP, Kbd, Badge, Separator, Skeleton, Spinner, Empty, Item.
- Overlay/navigation: Dialog, Alert Dialog, Sheet, Drawer, Popover, Hover Card, Tooltip, Dropdown Menu, Context Menu, Menubar, Navigation Menu, Command, Sidebar, Breadcrumb, Tabs, Accordion, Collapsible.
- Data/input: Table, Data Table recipe, Pagination, Select, Combobox, Checkbox, Radio Group, Switch, Slider, Calendar, Range Calendar, Progress, Scroll Area, Resizable, Avatar, Aspect Ratio, Carousel, Chart, Sonner/Toast, Alert.
- Any additional component present in the installed registry must be added to this list and to the usage table with a route/examples link.

## Audit gates

1. `docs/ui/component-usage.md` contains one row per installed component: installed path, primary surface, catalog example, owner, status.
2. A route/browser check verifies the catalog renders every component without console errors.
3. A CI/lint check rejects business imports from `$lib/components/ui/**`; business code uses `$lib/components/app/**` or `$lib/components/patterns/**`.
4. Report `installed but unused` honestly; resolve by a real product placement or a recorded decision.
