<script lang="ts">
	import { Spinner as UiSpinner } from '$lib/components/ui/spinner/index.js';
	import type { ComponentProps } from 'svelte';

	let { ...restProps }: ComponentProps<typeof UiSpinner> = $props();
</script>

<UiSpinner {...restProps} />
