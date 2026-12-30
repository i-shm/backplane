<script lang="ts">
	import { Input as UiInput } from '$lib/components/ui/input/index.js';
	import { cn, type WithElementRef } from '$lib/utils.js';
	import type { HTMLInputAttributes, HTMLInputTypeAttribute } from 'svelte/elements';

	type NonFileInputType = Exclude<HTMLInputTypeAttribute, 'file'>;

	let {
		ref = $bindable(null),
		value = $bindable(''),
		type = 'text',
		class: className,
		...restProps
	}: WithElementRef<Omit<HTMLInputAttributes, 'type' | 'files'>> & {
		type?: NonFileInputType;
		value?: string;
	} = $props();
</script>

<UiInput
	bind:ref
	bind:value
	{type}
	class={cn(
		'bp-transition h-7 rounded-none border-border bg-background text-xs text-foreground placeholder:text-muted-foreground/80 shadow-none focus-visible:border-primary focus-visible:ring-1 focus-visible:ring-primary/40',
		className
	)}
	{...restProps}
/>
