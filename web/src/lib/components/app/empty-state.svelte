<script lang="ts">
	import * as Empty from '$lib/components/ui/empty/index.js';
	import { cn } from '$lib/utils.js';
	import type { Snippet } from 'svelte';

	let {
		title,
		description,
		icon,
		actions,
		class: className
	}: {
		title: string;
		description?: string;
		icon?: Snippet;
		actions?: Snippet;
		class?: string;
	} = $props();
</script>

<Empty.Root
	class={cn(
		'rounded-none border border-dashed border-border bg-background/50 p-6 md:p-8',
		className
	)}
>
	<Empty.Header>
		{#if icon}
			<Empty.Media
				variant="icon"
				class="rounded-none border border-border bg-card text-muted-foreground"
			>
				{@render icon()}
			</Empty.Media>
		{/if}
		<Empty.Title class="font-mono text-xs font-semibold uppercase tracking-[0.04em] text-foreground">
			{title}
		</Empty.Title>
		{#if description}
			<Empty.Description class="max-w-md text-xs text-muted-foreground">
				{description}
			</Empty.Description>
		{/if}
	</Empty.Header>
	{#if actions}
		<Empty.Content>
			{@render actions()}
		</Empty.Content>
	{/if}
</Empty.Root>
