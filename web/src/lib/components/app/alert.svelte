<script lang="ts">
	import * as UiAlert from '$lib/components/ui/alert/index.js';
	import type { AlertVariant } from '$lib/components/ui/alert/index.js';
	import { cn } from '$lib/utils.js';
	import type { Snippet } from 'svelte';

	let {
		variant = 'default',
		title,
		description,
		icon,
		action,
		children,
		class: className
	}: {
		variant?: AlertVariant;
		title?: string;
		description?: string;
		icon?: Snippet;
		action?: Snippet;
		children?: Snippet;
		class?: string;
	} = $props();
</script>

<UiAlert.Root
	{variant}
	class={cn(
		'min-w-0 rounded-none border border-border px-3 py-2.5 shadow-none',
		variant === 'destructive'
			? 'border-l-2 border-l-destructive bg-destructive/8'
			: 'border-l-2 border-l-[var(--bp-warn)] bg-card',
		className
	)}
>
	{#if icon}
		{@render icon()}
	{/if}
	{#if title}
		<UiAlert.Title class="min-w-0 break-words font-mono text-[11px] font-semibold uppercase tracking-[0.04em]">
			{title}
		</UiAlert.Title>
	{/if}
	{#if description || children}
		<UiAlert.Description class="min-w-0 break-words text-xs text-muted-foreground">
			{#if description}
				<p class="break-words">{description}</p>
			{/if}
			{@render children?.()}
		</UiAlert.Description>
	{/if}
	{#if action}
		<UiAlert.Action>
			{@render action()}
		</UiAlert.Action>
	{/if}
</UiAlert.Root>
