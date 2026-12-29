<script lang="ts">
	import { Skeleton as UiSkeleton } from '$lib/components/ui/skeleton/index.js';
	import { cn } from '$lib/utils.js';
	import type { HTMLAttributes } from 'svelte/elements';

	let {
		class: className,
		...restProps
	}: HTMLAttributes<HTMLDivElement> = $props();
</script>

<UiSkeleton class={cn('rounded-none', className)} {...restProps} />
