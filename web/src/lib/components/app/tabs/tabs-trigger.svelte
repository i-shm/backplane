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
		'bp-transition min-h-10 flex-none whitespace-nowrap rounded-none border-0 px-1 py-2 font-mono text-[11px] font-medium uppercase tracking-[0.06em] text-muted-foreground after:bg-primary hover:text-foreground data-active:text-primary md:min-h-0',
		className
	)}
	{...restProps}
>
	{@render children?.()}
</UiTabs.Trigger>
