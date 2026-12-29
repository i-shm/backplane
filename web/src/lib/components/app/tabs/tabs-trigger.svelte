<script lang="ts">
	import * as UiTabs from '$lib/components/ui/tabs/index.js';
	import { cn } from '$lib/utils.js';
	import type { ComponentProps } from 'svelte';

	let {
		ref = $bindable(null),
		class: className,
		children,
		...restProps
	}: ComponentProps<typeof UiTabs.Trigger> = $props();
</script>

<UiTabs.Trigger
	bind:ref
	class={cn(
		'min-h-10 flex-none whitespace-nowrap rounded-none border-0 px-1 py-1.5 text-xs font-medium text-muted-foreground data-active:text-foreground md:min-h-0',
		className
	)}
	{...restProps}
>
	{@render children?.()}
</UiTabs.Trigger>
