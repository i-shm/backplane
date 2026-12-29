<script lang="ts">
	import { Separator as UiSeparator } from '$lib/components/ui/separator/index.js';
	import type { ComponentProps } from 'svelte';

	let { ...restProps }: ComponentProps<typeof UiSeparator> = $props();
</script>

<UiSeparator {...restProps} />
