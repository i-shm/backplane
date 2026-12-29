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

<UiAlert.Root {variant} class={cn('rounded-none px-3 py-2.5 shadow-none', className)}>
	{#if icon}
		{@render icon()}
	{/if}
	{#if title}
		<UiAlert.Title class="text-xs font-medium">{title}</UiAlert.Title>
	{/if}
	{#if description || children}
		<UiAlert.Description class="text-xs">
			{#if description}
				<p>{description}</p>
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
