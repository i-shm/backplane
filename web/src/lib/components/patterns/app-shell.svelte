<!-- Minimal sticky top bar shell with centered content column and global Create Instance dialog. -->
<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { createQuery } from '@tanstack/svelte-query';
	import MoonIcon from '@lucide/svelte/icons/moon';
	import PlusIcon from '@lucide/svelte/icons/plus';
	import SunIcon from '@lucide/svelte/icons/sun';
	import { getFleetOptions } from '$lib/api/generated/@tanstack/svelte-query.gen';
	import type { CreateInstanceResponse } from '$lib/api/generated/types.gen';
	import LocaleSwitcher from '$lib/components/app/locale-switcher.svelte';
	import CreateInstanceDialog from '$lib/components/patterns/create-instance-dialog.svelte';
	import { Button } from '$lib/components/ui/button/index.js';
	import * as Tooltip from '$lib/components/ui/tooltip/index.js';
	import { t } from '$lib/i18n';
	import { fleetActiveJob } from '$lib/state/active-job.svelte';
	import { fleetUi } from '$lib/state/fleet-ui.svelte';
	import { consoleTheme } from '$lib/state/theme.svelte';
	import type { Snippet } from 'svelte';

	let { children }: { children: Snippet } = $props();

	const fleetQuery = createQuery(() => getFleetOptions());
	const pathname = $derived(page.url.pathname);
	const isFleetActive = $derived(
		pathname === '/' || pathname.startsWith('/nodes') || pathname.startsWith('/instances')
	);
	const canCreateInstance = $derived(
		Boolean(fleetQuery.data && fleetQuery.data.nodes.length > 0)
	);

	function handleInstanceCreated(response: CreateInstanceResponse) {
		fleetActiveJob.set({
			job: response.job,
			instanceName: response.instance.name
		});
		fleetUi.createDialogOpen = false;
		void goto('/');
	}
</script>

<Tooltip.Provider delayDuration={180}>
	<div class="flex min-h-dvh min-w-0 flex-col bg-background text-foreground">
		<header class="sticky top-0 z-20 border-b border-border bg-background">
			<div
				class="mx-auto flex h-12 w-full max-w-6xl min-w-0 items-center justify-between gap-2 px-3 sm:px-6"
			>
				<div class="flex min-w-0 items-center gap-4">
					<a
						href="/"
						class="shrink-0 text-sm font-semibold tracking-tight text-foreground outline-none focus-visible:ring-2 focus-visible:ring-ring"
					>
						{t('app.name')}
					</a>
					<nav aria-label={t('shell.navigationTitle')} class="flex min-w-0 items-center gap-1">
						<a
							href="/"
							aria-current={isFleetActive ? 'page' : undefined}
							class="bp-transition inline-flex h-7 items-center px-2 text-xs font-medium outline-none focus-visible:ring-2 focus-visible:ring-ring {isFleetActive
								? 'bg-muted text-foreground'
								: 'text-muted-foreground hover:bg-muted/60 hover:text-foreground'}"
						>
							{t('fleet.heading')}
						</a>
					</nav>
				</div>

				<div class="flex shrink-0 items-center gap-1.5 sm:gap-2">
					<LocaleSwitcher compact class="w-auto px-2" />

					<Button
						variant="outline"
						size="icon"
						class="rounded-none shadow-none"
						aria-label={consoleTheme.current === 'dark'
							? t('shell.theme.toLight')
							: t('shell.theme.toDark')}
						title={consoleTheme.current === 'dark'
							? t('shell.theme.toLight')
							: t('shell.theme.toDark')}
						onclick={() => consoleTheme.toggle()}
					>
						{#if consoleTheme.current === 'dark'}
							<SunIcon class="size-3.5" />
						{:else}
							<MoonIcon class="size-3.5" />
						{/if}
					</Button>

					<Button
						variant="default"
						size="default"
						class="rounded-none px-2.5 shadow-none"
						disabled={!canCreateInstance}
						onclick={() => fleetUi.openCreateDialog()}
					>
						<PlusIcon class="size-3.5" />
						<span class="hidden sm:inline">{t('shell.newInstance')}</span>
						<span class="sm:hidden">{t('shell.nav.create')}</span>
					</Button>
				</div>
			</div>
		</header>

		<main class="mx-auto flex w-full max-w-6xl min-w-0 flex-1 flex-col gap-6 px-3 py-5 sm:px-6 sm:py-6">
			{@render children()}
		</main>
	</div>

	<CreateInstanceDialog
		bind:open={fleetUi.createDialogOpen}
		nodes={fleetQuery.data?.nodes ?? []}
		onCreated={handleInstanceCreated}
	/>
</Tooltip.Provider>
