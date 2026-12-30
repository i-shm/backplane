<script lang="ts">
	import * as UiTabs from '$lib/components/ui/tabs/index.js';
	import { cn } from '$lib/utils.js';
	import type { ComponentProps } from 'svelte';

	let {
		ref = $bindable(null),
		variant = 'line',
		class: className,
		children,
		...restProps
	}: ComponentProps<typeof UiTabs.List> = $props();
</script>

<UiTabs.List
	bind:ref
	{variant}
	class={cn(
		'w-full max-w-full flex-nowrap justify-start gap-5 overflow-x-auto rounded-none border-b border-border bg-transparent p-0',
		className
	)}
	{...restProps}
>
	{@render children?.()}
</UiTabs.List>
