<!-- Root providers: configure the same-origin generated API client once, then provide TanStack Query and the app shell. -->
<script lang="ts">
	import './layout.css';
	import { QueryClient, QueryClientProvider } from '@tanstack/svelte-query';
	import favicon from '$lib/assets/favicon.svg';
	import { configureApiClient } from '$lib/api/client';
	import Toaster from '$lib/components/app/toaster.svelte';
	import AppShell from '$lib/components/patterns/app-shell.svelte';
	import { i18n } from '$lib/i18n';
	import { consoleTheme } from '$lib/state/theme.svelte';
	import type { LayoutProps } from './$types';

	configureApiClient();
	i18n.init();
	consoleTheme.init();

	const queryClient = new QueryClient({
		defaultOptions: {
			queries: {
				staleTime: 10_000,
				retry: 1,
				refetchOnWindowFocus: false
			}
		}
	});

	let { children }: LayoutProps = $props();
</script>

<svelte:head>
	<link rel="icon" href={favicon} />
</svelte:head>

<QueryClientProvider client={queryClient}>
	<AppShell>
		{@render children()}
	</AppShell>
	<Toaster />
</QueryClientProvider>
