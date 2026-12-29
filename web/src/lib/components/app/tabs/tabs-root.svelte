<script lang="ts">
	import * as UiTabs from '$lib/components/ui/tabs/index.js';
	import type { ComponentProps } from 'svelte';

	let {
		ref = $bindable(null),
		value = $bindable(''),
		children,
		...restProps
	}: ComponentProps<typeof UiTabs.Root> = $props();
</script>

<UiTabs.Root bind:ref bind:value {...restProps}>
	{@render children?.()}
</UiTabs.Root>
