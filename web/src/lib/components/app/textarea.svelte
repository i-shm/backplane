<script lang="ts">
	import { Textarea as UiTextarea } from '$lib/components/ui/textarea/index.js';
	import { cn, type WithElementRef, type WithoutChildren } from '$lib/utils.js';
	import type { HTMLTextareaAttributes } from 'svelte/elements';

	let {
		ref = $bindable(null),
		value = $bindable(''),
		class: className,
		...restProps
	}: WithoutChildren<WithElementRef<HTMLTextareaAttributes>> & {
		value?: string;
	} = $props();
</script>

<UiTextarea
	bind:ref
	bind:value
	class={cn(
		'bp-transition min-h-16 rounded-none border-border bg-background text-xs text-foreground placeholder:text-muted-foreground/80 shadow-none focus-visible:border-primary focus-visible:ring-1 focus-visible:ring-primary/40',
		className
	)}
	{...restProps}
/>
