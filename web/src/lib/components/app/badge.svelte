<script lang="ts">
	import { Badge as UiBadge, type BadgeVariant } from '$lib/components/ui/badge/index.js';
	import { cn, type WithElementRef } from '$lib/utils.js';
	import type { HTMLAnchorAttributes } from 'svelte/elements';

	let {
		ref = $bindable(null),
		variant = 'outline',
		class: className,
		children,
		...restProps
	}: WithElementRef<HTMLAnchorAttributes> & {
		variant?: BadgeVariant;
	} = $props();
</script>

<UiBadge
	bind:ref
	{variant}
	class={cn(
		'rounded-none border-border px-1.5 py-0 font-mono text-[10px] font-medium tracking-[0.04em] tabular-nums',
		className
	)}
	{...restProps}
>
	{@render children?.()}
</UiBadge>
