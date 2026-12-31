<script lang="ts">
	import * as Card from '$lib/components/ui/card/index.js';
	import { cn } from '$lib/utils.js';
	import type { Snippet } from 'svelte';

	let {
		kicker,
		title,
		description,
		actions,
		footer,
		children,
		noPadding = false,
		class: className
	}: {
		kicker?: string;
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
		'min-w-0 gap-0 rounded-none border border-border bg-card py-0 ring-0 shadow-none',
		className
	)}
>
	{#if kicker || title || description || actions}
		<Card.Header
			class="flex flex-col gap-2 rounded-none border-b border-border px-4 py-3 [.border-b]:pb-3 md:grid md:gap-1"
		>
			<div class="flex min-w-0 flex-col gap-0.5">
				{#if kicker}
					<span class="text-xs text-muted-foreground">{kicker}</span>
				{/if}
				{#if title}
					<Card.Title
						class="min-w-0 break-words text-sm font-semibold tracking-tight text-foreground"
					>
						{title}
					</Card.Title>
				{/if}
				{#if description}
					<Card.Description class="min-w-0 break-words text-xs text-muted-foreground">
						{description}
					</Card.Description>
				{/if}
			</div>
			{#if actions}
				<Card.Action
					class="col-auto row-span-1 row-start-auto flex w-full min-w-0 flex-wrap items-center gap-2 justify-self-stretch md:col-start-2 md:row-span-2 md:row-start-1 md:w-auto md:justify-self-end"
				>
					{@render actions()}
				</Card.Action>
			{/if}
		</Card.Header>
	{/if}
	<Card.Content class={cn('min-w-0', noPadding ? 'p-0' : 'p-4')}>
		{@render children?.()}
	</Card.Content>
	{#if footer}
		<Card.Footer class="min-w-0 rounded-none border-t border-border px-4 py-3 [.border-t]:pt-3">
			{@render footer()}
		</Card.Footer>
	{/if}
</Card.Root>
