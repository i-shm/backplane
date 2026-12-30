<script lang="ts">
	import { Toaster as UiToaster } from '$lib/components/ui/sonner/index.js';
	import { consoleTheme } from '$lib/state/theme.svelte';
	import type { ComponentProps } from 'svelte';

	let { ...restProps }: ComponentProps<typeof UiToaster> = $props();
</script>

<UiToaster
	theme={consoleTheme.current}
	toastOptions={{
		classes: {
			toast: 'rounded-none border border-border bg-popover text-popover-foreground shadow-none font-sans text-xs'
		}
	}}
	{...restProps}
/>
