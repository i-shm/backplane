<script lang="ts">
	import { Toaster as UiToaster } from '$lib/components/ui/sonner/index.js';
	import type { ComponentProps } from 'svelte';

	let { ...restProps }: ComponentProps<typeof UiToaster> = $props();
</script>

<UiToaster {...restProps} />
