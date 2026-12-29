<script lang="ts">
	import * as UiTabs from '$lib/components/ui/tabs/index.js';
	import { cn } from '$lib/utils.js';
	import type { ComponentProps } from 'svelte';

	let {
		ref = $bindable(null),
		class: className,
		children,
		...restProps
	}: ComponentProps<typeof UiTabs.Content> = $props();
</script>

<UiTabs.Content bind:ref class={cn('pt-3', className)} {...restProps}>
	{@render children?.()}
</UiTabs.Content>
