<script lang="ts">
	import { Badge } from '$lib/components/ui/badge/index.js';
	import { Input } from '$lib/components/ui/input/index.js';
	import CatalogDataAgent from './catalog-data-agent.svelte';
	import CatalogDisplayFeedback from './catalog-display-feedback.svelte';
	import CatalogInputsForms from './catalog-inputs-forms.svelte';
	import CatalogOverlaysNav from './catalog-overlays-nav.svelte';

	const allComponents = [
		'accordion',
		'alert',
		'alert-dialog',
		'aspect-ratio',
		'attachment',
		'avatar',
		'badge',
		'breadcrumb',
		'bubble',
		'button',
		'button-group',
		'calendar',
		'card',
		'carousel',
		'chart',
		'checkbox',
		'code-block',
		'collapsible',
		'command',
		'context-menu',
		'dialog',
		'drawer',
		'dropdown-menu',
		'empty',
		'field',
		'hover-card',
		'input',
		'input-group',
		'input-otp',
		'item',
		'kbd',
		'label',
		'marker',
		'menubar',
		'message',
		'message-scroller',
		'native-select',
		'navigation-menu',
		'pagination',
		'popover',
		'progress',
		'questionnaire',
		'radio-group',
		'range-calendar',
		'resizable',
		'scroll-area',
		'select',
		'separator',
		'sheet',
		'sidebar',
		'skeleton',
		'slider',
		'sonner',
		'spinner',
		'switch',
		'table',
		'tabs',
		'textarea',
		'toggle',
		'toggle-group',
		'tooltip',
		'trace'
	] as const;

	let filterText = $state('');

	const filteredLinks = $derived.by(() => {
		const term = filterText.trim().toLowerCase();
		if (!term) return allComponents;
		return allComponents.filter((name) => name.includes(term));
	});
</script>

<svelte:head>
	<title>Component Catalog (62) — Backplane</title>
</svelte:head>

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-start justify-between gap-3 border-b border-border pb-3">
		<div class="flex flex-col gap-0.5">
			<div class="flex items-center gap-2">
				<h1 class="text-sm font-semibold tracking-tight text-foreground">
					Component Catalog
				</h1>
				<Badge variant="outline" class="rounded-none font-mono text-[11px] tabular-nums">
					{allComponents.length} / 62 installed
				</Badge>
			</div>
			<p class="text-[11px] text-muted-foreground">
				Admin design-system & regression catalog · shadcn-svelte@1.8.2 · preset b1D0dv84 (Mira /
				Neutral / Radius 0). Local state only; zero live API mutations.
			</p>
		</div>

		<Input
			bind:value={filterText}
			type="search"
			placeholder="Filter index..."
			aria-label="Filter component index"
			class="h-7 w-48 rounded-none"
		/>
	</div>

	<nav
		aria-label="Installed component index"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between">
			<span class="text-[11px] font-medium text-muted-foreground">
				Jump to component ({filteredLinks.length} shown)
			</span>
			<span class="font-mono text-[10px] text-muted-foreground">
				[data-component=&lt;name&gt;]
			</span>
		</div>
		<div class="flex flex-wrap gap-1.5">
			{#each filteredLinks as name (name)}
				<a
					href={`#component-${name}`}
					class="border border-border bg-background px-1.5 py-0.5 font-mono text-[11px] text-foreground transition-colors hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring"
				>
					{name}
				</a>
			{/each}
		</div>
	</nav>

	<div class="space-y-2">
		<h2 class="border-b border-border pb-1 text-xs font-semibold uppercase tracking-wider text-muted-foreground">
			1. Inputs &amp; Forms (16)
		</h2>
		<CatalogInputsForms />
	</div>

	<div class="space-y-2">
		<h2 class="border-b border-border pb-1 text-xs font-semibold uppercase tracking-wider text-muted-foreground">
			2. Display &amp; Feedback (15)
		</h2>
		<CatalogDisplayFeedback />
	</div>

	<div class="space-y-2">
		<h2 class="border-b border-border pb-1 text-xs font-semibold uppercase tracking-wider text-muted-foreground">
			3. Overlays &amp; Navigation (15)
		</h2>
		<CatalogOverlaysNav />
	</div>

	<div class="space-y-2">
		<h2 class="border-b border-border pb-1 text-xs font-semibold uppercase tracking-wider text-muted-foreground">
			4. Data, Layout &amp; Agent Primitives (16)
		</h2>
		<CatalogDataAgent />
	</div>
</div>
