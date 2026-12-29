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
	class={cn('min-h-16 rounded-none bg-background text-xs shadow-none', className)}
	{...restProps}
/>
