<script lang="ts">
	import * as Card from '$lib/components/ui/card/index.js';
	import { cn } from '$lib/utils.js';
	import type { Snippet } from 'svelte';

	let {
		title,
		description,
		actions,
		footer,
		children,
		noPadding = false,
		class: className
	}: {
		title?: string;
		description?: string;
		actions?: Snippet;
		footer?: Snippet;
		children?: Snippet;
		noPadding?: boolean;
		class?: string;
	} = $props();
</script>

<Card.Root
	class={cn(
		'gap-0 rounded-none border border-border bg-card py-0 ring-0 shadow-none',
		className
	)}
>
	{#if title || description || actions}
		<Card.Header class="border-b border-border px-3 py-2.5">
			{#if title}
				<Card.Title class="text-xs font-semibold tracking-tight text-foreground">
					{title}
				</Card.Title>
			{/if}
			{#if description}
				<Card.Description class="text-[11px] text-muted-foreground">
					{description}
				</Card.Description>
			{/if}
			{#if actions}
				<Card.Action class="flex items-center gap-2">
					{@render actions()}
				</Card.Action>
			{/if}
		</Card.Header>
	{/if}
	<Card.Content class={cn(noPadding ? 'p-0' : 'p-3')}>
		{@render children?.()}
	</Card.Content>
	{#if footer}
		<Card.Footer class="border-t border-border px-3 py-2">
			{@render footer()}
		</Card.Footer>
	{/if}
</Card.Root>
