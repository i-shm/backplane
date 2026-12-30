<!-- Signal Backplane global shell: 64px left rail (md+), top command bar with live status ticker, mobile top brand bar + bottom nav + drawer, Activity telemetry sheet, and global Create Instance sheet. -->
<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { createQuery } from '@tanstack/svelte-query';
	import ActivityIcon from '@lucide/svelte/icons/activity';
	import ArrowRightIcon from '@lucide/svelte/icons/arrow-right';
	import LayoutGridIcon from '@lucide/svelte/icons/layout-grid';
	import MenuIcon from '@lucide/svelte/icons/menu';
	import MoonIcon from '@lucide/svelte/icons/moon';
	import PlusIcon from '@lucide/svelte/icons/plus';
	import SearchIcon from '@lucide/svelte/icons/search';
	import SunIcon from '@lucide/svelte/icons/sun';
	import XIcon from '@lucide/svelte/icons/x';
	import { isTerminalJobStatus } from '$lib/api/client';
	import { getFleetOptions } from '$lib/api/generated/@tanstack/svelte-query.gen';
	import type { CreateInstanceResponse, JobSummary } from '$lib/api/generated/types.gen';
	import Badge from '$lib/components/app/badge.svelte';
	import Button from '$lib/components/app/button.svelte';
	import EmptyState from '$lib/components/app/empty-state.svelte';
	import Input from '$lib/components/app/input.svelte';
	import LocaleSwitcher from '$lib/components/app/locale-switcher.svelte';
	import StatusBadge from '$lib/components/app/status-badge.svelte';
	import StatusLed from '$lib/components/app/status-led.svelte';
	import CreateInstanceDialog from '$lib/components/patterns/create-instance-dialog.svelte';
	import JobStatusPanel from '$lib/components/patterns/job-status-panel.svelte';
	import * as Breadcrumb from '$lib/components/ui/breadcrumb/index.js';
	import { Separator } from '$lib/components/ui/separator/index.js';
	import * as Sheet from '$lib/components/ui/sheet/index.js';
	import * as Tooltip from '$lib/components/ui/tooltip/index.js';
	import {
		formatNumber,
		formatRelativeTime,
		summarizeFleetVersionDrift,
		type SemanticTone
	} from '$lib/format';
	import { t } from '$lib/i18n';
	import { fleetActiveJob } from '$lib/state/active-job.svelte';
	import { fleetUi } from '$lib/state/fleet-ui.svelte';
	import { consoleTheme } from '$lib/state/theme.svelte';
	import type { Snippet } from 'svelte';

	let { children }: { children: Snippet } = $props();

	const fleetQuery = createQuery(() => getFleetOptions());
	const pathname = $derived(page.url.pathname);
	const isFleetActive = $derived(pathname === '/' || pathname.startsWith('/instances'));

	let mobileNavOpen = $state(false);
	let lastPathname = $state<string | null>(null);
	let inspectedJobId = $state<string | null>(null);
	let inspectedInstanceName = $state<string | null>(null);

	$effect(() => {
		const currentPath = pathname;
		if (lastPathname !== null && lastPathname !== currentPath) {
			mobileNavOpen = false;
		}
		lastPathname = currentPath;
	});

	const fleetDrift = $derived(
		fleetQuery.data ? summarizeFleetVersionDrift(fleetQuery.data.instances) : null
	);

	const attentionCount = $derived.by(() => {
		const data = fleetQuery.data;
		if (!data) return 0;
		return (
			data.summary.degraded_instances +
			data.summary.offline_nodes +
			(fleetDrift?.driftedCount ?? 0)
		);
	});

	const systemStatus = $derived.by((): { tone: SemanticTone; pulse: boolean; label: string } => {
		if (fleetQuery.isError) {
			return { tone: 'error', pulse: false, label: t('shell.status.error') };
		}
		if (fleetQuery.isPending && !fleetQuery.data) {
			return { tone: 'warn', pulse: true, label: t('shell.status.syncing') };
		}
		if (!fleetQuery.data) {
			return { tone: 'muted', pulse: false, label: t('shell.status.syncing') };
		}
		if (fleetQuery.data.summary.degraded_instances > 0 || fleetQuery.data.summary.offline_nodes > 0) {
			return { tone: 'error', pulse: true, label: t('shell.status.attention') };
		}
		if ((fleetDrift?.driftedCount ?? 0) > 0) {
			return { tone: 'warn', pulse: true, label: t('shell.status.attention') };
		}
		return { tone: 'ok', pulse: true, label: t('shell.status.nominal') };
	});

	const activeJob = $derived(fleetActiveJob.current);
	const hasLiveJob = $derived(
		activeJob !== null && !isTerminalJobStatus(activeJob.job.status)
	);
	const hasDownloadableArchive = $derived(
		activeJob !== null &&
			activeJob.job.status === 'succeeded' &&
			(activeJob.job.kind === 'archive_instance' || activeJob.job.kind === 'export_instance')
	);

	const recentInstanceJobs = $derived.by(() => {
		const items = fleetQuery.data?.instances ?? [];
		return items
			.filter((item) => item.managed === true && Boolean(item.last_job_id))
			.slice()
			.sort((a, b) => Date.parse(b.updated_at) - Date.parse(a.updated_at));
	});

	const currentInstanceName = $derived.by(() => {
		if (!pathname.startsWith('/instances/')) return null;
		const rawId = pathname.slice('/instances/'.length);
		let decodedId = rawId;
		try {
			decodedId = decodeURIComponent(rawId);
		} catch {
			decodedId = rawId;
		}
		const found = fleetQuery.data?.instances.find((item) => item.id === decodedId);
		return found?.name ?? decodedId;
	});

	const breadcrumbs = $derived.by(() => {
		if (pathname === '/') {
			return [{ label: t('shell.nav.fleet'), href: null as string | null }];
		}
		if (pathname.startsWith('/instances/')) {
			return [
				{ label: t('shell.nav.fleet'), href: '/' },
				{
					label: currentInstanceName || t('shell.breadcrumb.instanceFallback'),
					href: null as string | null
				}
			];
		}
		return [{ label: t('app.name'), href: null as string | null }];
	});

	const canCreateInstance = $derived(
		Boolean(fleetQuery.data && fleetQuery.data.nodes.length > 0)
	);

	function handleCommandSearchKeydown(event: KeyboardEvent) {
		if (event.key === 'Enter' && pathname !== '/') {
			void goto('/');
		}
	}

	function handleInstanceCreated(response: CreateInstanceResponse) {
		fleetActiveJob.set({
			job: response.job,
			instanceName: response.instance.name
		});
		if (pathname !== '/') {
			fleetUi.openActivity();
		}
	}

	function handleActivityJobChange(job: JobSummary) {
		fleetActiveJob.updateJob(job);
	}
</script>

<Tooltip.Provider delayDuration={180}>
	<div class="flex min-h-dvh min-w-0 max-w-full bg-background text-foreground">
		<!-- Desktop 64px Left Signal Rail (md+) -->
		<aside
			aria-label={t('shell.navigationTitle')}
			class="sticky top-0 hidden h-dvh w-16 shrink-0 flex-col justify-between border-r border-border bg-sidebar text-sidebar-foreground md:flex"
		>
			<!-- Top: Geometric Backplane Emblem + Live Signal LED -->
			<div class="flex flex-col items-center">
				<a
					href="/"
					title={`${t('app.name')} — ${systemStatus.label}`}
					class="bp-transition flex h-11 w-full flex-col items-center justify-center gap-0.5 border-b border-border outline-none hover:bg-sidebar-accent focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
				>
					<span class="relative flex items-center justify-center">
						<svg
							width="22"
							height="22"
							viewBox="0 0 24 24"
							fill="none"
							aria-hidden="true"
							class="text-foreground"
						>
							<rect x="2" y="2" width="20" height="20" stroke="currentColor" stroke-opacity="0.32" />
							<rect x="6" y="5" width="2" height="14" fill="var(--bp-signal)" />
							<rect x="8" y="8" width="4" height="1.5" fill="var(--bp-signal)" />
							<rect x="12" y="6.5" width="6" height="4.5" stroke="var(--bp-signal)" stroke-width="1.2" />
							<rect x="8" y="14.5" width="4" height="1.5" fill="currentColor" fill-opacity="0.45" />
							<rect x="12" y="13" width="6" height="4.5" stroke="currentColor" stroke-opacity="0.45" stroke-width="1.2" />
						</svg>
						<StatusLed
							tone={systemStatus.tone}
							pulse={systemStatus.pulse}
							size="xs"
							class="absolute -top-0.5 -right-1"
						/>
					</span>
				</a>

				<!-- Primary vertical nav -->
				<nav class="flex w-full flex-col items-center gap-1 py-2">
					<Tooltip.Root>
						<Tooltip.Trigger>
							{#snippet child({ props })}
								<a
									href="/"
									aria-current={isFleetActive ? 'page' : undefined}
									class="bp-transition relative flex h-12 w-full flex-col items-center justify-center gap-1 outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring {isFleetActive
										? 'bg-sidebar-accent text-sidebar-accent-foreground'
										: 'text-muted-foreground hover:bg-sidebar-accent/50 hover:text-foreground'}"
									{...props}
								>
									{#if isFleetActive}
										<span
											aria-hidden="true"
											class="absolute inset-y-1.5 left-0 w-0.5 bg-primary"
										></span>
									{/if}
									<LayoutGridIcon class="size-4" />
									<span class="font-mono text-[9px] uppercase tracking-[0.06em]">
										{t('shell.nav.fleet')}
									</span>
								</a>
							{/snippet}
						</Tooltip.Trigger>
						<Tooltip.Content
							side="right"
							arrowClasses="bg-popover fill-popover"
							class="rounded-none border border-border bg-popover font-mono text-[11px] text-popover-foreground"
						>
							{t('shell.nav.fleet')}
						</Tooltip.Content>
					</Tooltip.Root>

					<Tooltip.Root>
						<Tooltip.Trigger>
							{#snippet child({ props })}
								<button
									type="button"
									onclick={() => fleetUi.openActivity()}
									aria-expanded={fleetUi.activityOpen}
									class="bp-transition relative flex h-12 w-full flex-col items-center justify-center gap-1 outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring {fleetUi.activityOpen
										? 'bg-sidebar-accent text-sidebar-accent-foreground'
										: 'text-muted-foreground hover:bg-sidebar-accent/50 hover:text-foreground'}"
									{...props}
								>
									{#if fleetUi.activityOpen}
										<span
											aria-hidden="true"
											class="absolute inset-y-1.5 left-0 w-0.5 bg-primary"
										></span>
									{/if}
									<span class="relative">
										<ActivityIcon class="size-4" />
										{#if hasLiveJob || hasDownloadableArchive}
											<StatusLed
												tone={hasLiveJob ? 'warn' : 'ok'}
												pulse={hasLiveJob}
												size="xs"
												class="absolute -top-0.5 -right-1"
											/>
										{/if}
									</span>
									<span class="font-mono text-[9px] uppercase tracking-[0.06em]">
										{t('shell.nav.activity')}
									</span>
								</button>
							{/snippet}
						</Tooltip.Trigger>
						<Tooltip.Content
							side="right"
							arrowClasses="bg-popover fill-popover"
							class="rounded-none border border-border bg-popover font-mono text-[11px] text-popover-foreground"
						>
							{t('activity.title')}
						</Tooltip.Content>
					</Tooltip.Root>
				</nav>
			</div>

			<!-- Bottom: Locale switcher, Theme switch, Live Status Signal -->
			<div class="flex flex-col items-center gap-2 border-t border-border p-1.5">
				<LocaleSwitcher compact class="w-full" />

				<Tooltip.Root>
					<Tooltip.Trigger>
						{#snippet child({ props })}
							<Button
								variant="outline"
								size="icon"
								class="h-8 w-full border-border bg-background text-muted-foreground hover:text-foreground"
								aria-label={consoleTheme.current === 'dark'
									? t('shell.theme.switchToLight')
									: t('shell.theme.switchToDark')}
								onclick={() => consoleTheme.toggle()}
								{...props}
							>
								{#if consoleTheme.current === 'dark'}
									<SunIcon class="size-3.5" />
								{:else}
									<MoonIcon class="size-3.5" />
								{/if}
							</Button>
						{/snippet}
					</Tooltip.Trigger>
					<Tooltip.Content
						side="right"
						arrowClasses="bg-popover fill-popover"
						class="rounded-none border border-border bg-popover font-mono text-[11px] text-popover-foreground"
					>
						{consoleTheme.current === 'dark'
							? t('shell.theme.switchToLight')
							: t('shell.theme.switchToDark')}
					</Tooltip.Content>
				</Tooltip.Root>

				<Tooltip.Root>
					<Tooltip.Trigger>
						{#snippet child({ props })}
							<div
								class="flex w-full items-center justify-center gap-1 border border-border bg-background py-1 font-mono text-[9px] tracking-[0.08em] text-muted-foreground"
								{...props}
							>
								<StatusLed tone={systemStatus.tone} pulse={systemStatus.pulse} size="xs" />
								<span>P3</span>
							</div>
						{/snippet}
					</Tooltip.Trigger>
					<Tooltip.Content
						side="right"
						arrowClasses="bg-popover fill-popover"
						class="rounded-none border border-border bg-popover font-mono text-[11px] text-popover-foreground"
					>
						{systemStatus.label} · {t('app.phaseBadge')}
					</Tooltip.Content>
				</Tooltip.Root>
			</div>
		</aside>

		<!-- Main Workspace Column -->
		<div class="flex min-w-0 flex-1 flex-col overflow-x-clip">
			<!-- Top Command Bar (Desktop) & Top Brand Bar (Mobile) -->
			<header
				class="sticky top-0 z-20 flex h-12 shrink-0 items-center justify-between gap-2 border-b border-border bg-background px-3 md:h-11 md:px-4"
			>
				<!-- Mobile Top Brand Bar (< md) -->
				<div class="flex min-w-0 items-center gap-2 md:hidden">
					<a
						href="/"
						class="flex min-w-0 items-center gap-2 outline-none focus-visible:ring-2 focus-visible:ring-ring"
					>
						<StatusLed tone={systemStatus.tone} pulse={systemStatus.pulse} size="sm" />
						<span class="truncate font-mono text-xs font-bold uppercase tracking-[0.14em] text-foreground">
							{t('app.name')}
						</span>
					</a>
					{#if fleetQuery.data}
						<span class="truncate font-mono text-[10px] text-muted-foreground tabular-nums">
							{formatNumber(fleetQuery.data.summary.online_nodes)}/{formatNumber(
								fleetQuery.data.summary.total_nodes
							)}N
						</span>
					{/if}
				</div>

				<!-- Desktop Command Bar Left: Wordmark + Breadcrumb + Live System Ticker -->
				<div class="hidden min-w-0 items-center gap-2.5 md:flex">
					<a
						href="/"
						class="bp-transition shrink-0 font-mono text-xs font-bold uppercase tracking-[0.16em] text-foreground hover:text-primary outline-none focus-visible:ring-2 focus-visible:ring-ring"
					>
						{t('app.name')}
					</a>
					<Separator orientation="vertical" class="h-4 bg-border" />
					<Breadcrumb.Root class="min-w-0">
						<Breadcrumb.List class="flex-nowrap font-mono text-[11px]">
							{#each breadcrumbs as crumb, idx (crumb.label + idx)}
								{#if idx > 0}
									<Breadcrumb.Separator />
								{/if}
								<Breadcrumb.Item class="min-w-0">
									{#if crumb.href}
										<Breadcrumb.Link
											href={crumb.href}
											class="truncate uppercase tracking-[0.06em] text-muted-foreground hover:text-foreground"
										>
											{crumb.label}
										</Breadcrumb.Link>
									{:else}
										<Breadcrumb.Page class="truncate font-medium text-foreground">
											{crumb.label}
										</Breadcrumb.Page>
									{/if}
								</Breadcrumb.Item>
							{/each}
						</Breadcrumb.List>
					</Breadcrumb.Root>

					<Separator orientation="vertical" class="hidden h-4 bg-border lg:block" />

					<!-- Live System Status Ticker -->
					<div
						class="hidden items-center gap-2 border border-border bg-card px-2 py-1 font-mono text-[10px] tracking-[0.05em] tabular-nums lg:inline-flex"
					>
						<StatusLed tone={systemStatus.tone} pulse={systemStatus.pulse} size="xs" />
						{#if fleetQuery.isError}
							<span class="bp-danger-text">{t('shell.ticker.error')}</span>
						{:else if fleetQuery.isPending && !fleetQuery.data}
							<span class="text-muted-foreground">{t('shell.ticker.loading')}</span>
						{:else if fleetQuery.data}
							<span
								class={attentionCount > 0
									? fleetQuery.data.summary.degraded_instances > 0 ||
										fleetQuery.data.summary.offline_nodes > 0
										? 'bp-danger-text'
										: 'bp-warn-text'
									: 'bp-signal-text'}
							>
								{attentionCount > 0
									? t('shell.ticker.attention', { count: formatNumber(attentionCount) })
									: t('shell.ticker.nominal')}
							</span>
							<span class="text-muted-foreground">
								{t('shell.ticker.counts', {
									online: formatNumber(fleetQuery.data.summary.online_nodes),
									total: formatNumber(fleetQuery.data.summary.total_nodes),
									running: formatNumber(fleetQuery.data.summary.running_instances)
								})}
							</span>
						{/if}
					</div>
				</div>

				<!-- Desktop Command Bar Right: Global Search + Create Instance -->
				<div class="hidden shrink-0 items-center gap-2 md:flex">
					<div class="relative flex items-center">
						<SearchIcon
							class="pointer-events-none absolute left-2 size-3 text-muted-foreground"
						/>
						<Input
							bind:value={fleetUi.search}
							type="search"
							placeholder={t('shell.searchPlaceholder')}
							aria-label={t('shell.searchAria')}
							onkeydown={handleCommandSearchKeydown}
							class="h-7 w-52 bg-card pl-7 pr-6 font-mono text-[11px] lg:w-64"
						/>
						{#if fleetUi.search.trim().length > 0}
							<button
								type="button"
								onclick={() => (fleetUi.search = '')}
								aria-label={t('common.clear')}
								class="bp-transition absolute right-1.5 flex size-4 items-center justify-center text-muted-foreground hover:text-foreground"
							>
								<XIcon class="size-3" />
							</button>
						{/if}
					</div>

					<Button
						variant="default"
						size="sm"
						class="h-7 px-2.5 font-mono text-[11px] uppercase tracking-[0.04em]"
						disabled={!canCreateInstance}
						onclick={() => fleetUi.openCreateDialog()}
					>
						<PlusIcon class="size-3.5" />
						<span>{t('actions.createInstance')}</span>
					</Button>
				</div>

				<!-- Mobile Top Bar Right (< md): Compact Language Switcher + Quick Create -->
				<div class="flex shrink-0 items-center gap-1.5 md:hidden">
					<LocaleSwitcher compact class="h-8 w-14" />
					<Button
						variant="default"
						size="sm"
						class="h-8 px-2 font-mono text-[10px] uppercase tracking-[0.04em]"
						disabled={!canCreateInstance}
						onclick={() => fleetUi.openCreateDialog()}
					>
						<PlusIcon class="size-3.5" />
						<span>{t('shell.nav.create')}</span>
					</Button>
				</div>
			</header>

			<!-- Page Main Content (extra bottom padding on mobile for fixed bottom nav) -->
			<main class="flex min-w-0 flex-1 flex-col gap-4 p-3 pb-20 md:p-4 md:pb-6">
				{@render children()}
			</main>
		</div>
	</div>

	<!-- Mobile Bottom Navigation Bar (< md) -->
	<nav
		aria-label={t('shell.navigationTitle')}
		class="fixed inset-x-0 bottom-0 z-30 grid h-14 grid-cols-4 border-t border-border bg-sidebar md:hidden"
	>
		<a
			href="/"
			aria-current={isFleetActive ? 'page' : undefined}
			class="bp-transition relative flex min-h-12 flex-col items-center justify-center gap-0.5 outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring {isFleetActive
				? 'text-primary'
				: 'text-muted-foreground'}"
		>
			{#if isFleetActive}
				<span aria-hidden="true" class="absolute inset-x-3 top-0 h-0.5 bg-primary"></span>
			{/if}
			<LayoutGridIcon class="size-4" />
			<span class="font-mono text-[10px] uppercase tracking-[0.05em]">{t('shell.nav.fleet')}</span>
		</a>

		<button
			type="button"
			onclick={() => fleetUi.openActivity()}
			aria-expanded={fleetUi.activityOpen}
			class="bp-transition relative flex min-h-12 flex-col items-center justify-center gap-0.5 outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring {fleetUi.activityOpen
				? 'text-primary'
				: 'text-muted-foreground'}"
		>
			<span class="relative">
				<ActivityIcon class="size-4" />
				{#if hasLiveJob || hasDownloadableArchive}
					<StatusLed
						tone={hasLiveJob ? 'warn' : 'ok'}
						pulse={hasLiveJob}
						size="xs"
						class="absolute -top-0.5 -right-1.5"
					/>
				{/if}
			</span>
			<span class="font-mono text-[10px] uppercase tracking-[0.05em]">
				{t('shell.nav.activity')}
			</span>
		</button>

		<button
			type="button"
			disabled={!canCreateInstance}
			onclick={() => fleetUi.openCreateDialog()}
			class="bp-transition flex min-h-12 flex-col items-center justify-center gap-0.5 text-foreground outline-none disabled:opacity-40 focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
		>
			<PlusIcon class="size-4 bp-signal-text" />
			<span class="font-mono text-[10px] uppercase tracking-[0.05em]">{t('shell.nav.create')}</span>
		</button>

		<button
			type="button"
			onclick={() => (mobileNavOpen = true)}
			aria-expanded={mobileNavOpen}
			aria-label={t('shell.openNavigation')}
			class="bp-transition flex min-h-12 flex-col items-center justify-center gap-0.5 text-muted-foreground outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
		>
			<MenuIcon class="size-4" />
			<span class="font-mono text-[10px] uppercase tracking-[0.05em]">{t('shell.nav.more')}</span>
		</button>
	</nav>

	<!-- Mobile Navigation & Settings Drawer (< md) -->
	<Sheet.Root bind:open={mobileNavOpen}>
		<Sheet.Content
			side="left"
			class="flex w-[min(19rem,88vw)] max-w-full flex-col gap-0 rounded-none border-r border-border bg-sidebar p-0 text-sidebar-foreground shadow-none md:hidden"
		>
			<Sheet.Header class="border-b border-border px-3.5 py-3 pr-10">
				<Sheet.Title class="font-mono text-xs font-bold uppercase tracking-[0.14em] text-foreground">
					{t('app.name')}
				</Sheet.Title>
				<Sheet.Description class="font-mono text-[10px] text-muted-foreground">
					{t('app.subtitle')}
				</Sheet.Description>
			</Sheet.Header>

			<div class="flex flex-1 flex-col gap-4 overflow-y-auto p-3">
				<div class="flex flex-col gap-1">
					<span class="bp-kicker px-2 py-1">{t('shell.nav.operations')}</span>
					<a
						href="/"
						onclick={() => (mobileNavOpen = false)}
						aria-current={isFleetActive ? 'page' : undefined}
						class="bp-transition flex min-h-11 items-center gap-2.5 border px-3 font-mono text-xs uppercase tracking-[0.05em] {isFleetActive
							? 'border-primary bg-sidebar-accent text-primary'
							: 'border-border bg-card text-foreground'}"
					>
						<LayoutGridIcon class="size-4 shrink-0" />
						<span class="truncate">{t('shell.nav.fleet')}</span>
					</a>
					<button
						type="button"
						onclick={() => {
							mobileNavOpen = false;
							fleetUi.openActivity();
						}}
						class="bp-transition flex min-h-11 items-center justify-between gap-2.5 border border-border bg-card px-3 font-mono text-xs uppercase tracking-[0.05em] text-foreground"
					>
						<span class="inline-flex items-center gap-2.5">
							<ActivityIcon class="size-4 shrink-0" />
							<span>{t('shell.nav.activity')}</span>
						</span>
						{#if hasLiveJob || hasDownloadableArchive}
							<StatusLed tone={hasLiveJob ? 'warn' : 'ok'} pulse={hasLiveJob} size="xs" />
						{/if}
					</button>
				</div>

				<div class="flex flex-col gap-2 border-t border-border pt-3">
					<span class="bp-kicker">{t('shell.languageSwitcher')}</span>
					<LocaleSwitcher class="w-full" />
				</div>

				<div class="flex flex-col gap-2 border-t border-border pt-3">
					<span class="bp-kicker">
						{consoleTheme.current === 'dark'
							? t('shell.theme.darkLabel')
							: t('shell.theme.lightLabel')}
					</span>
					<Button
						variant="outline"
						size="sm"
						class="min-h-11 w-full justify-between"
						onclick={() => consoleTheme.toggle()}
					>
						<span>
							{consoleTheme.current === 'dark'
								? t('shell.theme.switchToLight')
								: t('shell.theme.switchToDark')}
						</span>
						{#if consoleTheme.current === 'dark'}
							<SunIcon class="size-3.5" />
						{:else}
							<MoonIcon class="size-3.5" />
						{/if}
					</Button>
				</div>
			</div>

			<div class="border-t border-border bg-background/60 p-3">
				<div class="flex items-center justify-between gap-2 font-mono text-[10px] text-muted-foreground">
					<span class="inline-flex items-center gap-1.5">
						<StatusLed tone={systemStatus.tone} pulse={systemStatus.pulse} size="xs" />
						<span>{systemStatus.label}</span>
					</span>
					<Badge variant="outline">{t('app.phaseBadge')}</Badge>
				</div>
			</div>
		</Sheet.Content>
	</Sheet.Root>

	<!-- Activity / Job Signal Slide-Over Sheet -->
	<Sheet.Root bind:open={fleetUi.activityOpen}>
		<Sheet.Content
			side="right"
			class="flex w-[min(30rem,100vw)] max-w-full flex-col gap-0 rounded-none border-l border-border bg-card p-0 text-card-foreground shadow-none"
		>
			<Sheet.Header class="border-b border-border bg-background/70 px-4 py-3 pr-10">
				<span class="bp-kicker">{t('activity.kicker')}</span>
				<Sheet.Title class="text-sm font-semibold tracking-tight text-foreground">
					{t('activity.title')}
				</Sheet.Title>
				<Sheet.Description class="text-[11px] text-muted-foreground">
					{t('activity.desc')}
				</Sheet.Description>
			</Sheet.Header>

			<div class="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto p-4">
				{#if activeJob}
					<div class="flex flex-col gap-2">
						<span class="bp-kicker">{t('activity.activeHeading')}</span>
						<JobStatusPanel
							jobId={activeJob.job.id}
							initialJob={activeJob.job}
							instanceName={activeJob.instanceName}
							showInstanceLink={true}
							notifyOnTerminal={false}
							onJobChange={handleActivityJobChange}
							onDismiss={() => fleetActiveJob.clear()}
						/>
					</div>
				{/if}

				{#if inspectedJobId && inspectedJobId !== activeJob?.job.id}
					<div class="flex flex-col gap-2">
						<span class="bp-kicker">{t('jobPanel.titleLatest')}</span>
						<JobStatusPanel
							jobId={inspectedJobId}
							instanceName={inspectedInstanceName}
							showInstanceLink={true}
							notifyOnTerminal={false}
							onDismiss={() => {
								inspectedJobId = null;
								inspectedInstanceName = null;
							}}
						/>
					</div>
				{/if}

				<div class="flex flex-col gap-2">
					<span class="bp-kicker">{t('activity.recentHeading')}</span>
					{#if recentInstanceJobs.length === 0 && !activeJob}
						<EmptyState
							title={t('activity.emptyTitle')}
							description={t('activity.emptyDesc')}
						>
							{#snippet icon()}
								<ActivityIcon />
							{/snippet}
						</EmptyState>
					{:else if recentInstanceJobs.length === 0}
						<p class="font-mono text-[11px] text-muted-foreground">{t('common.noRecords')}</p>
					{:else}
						<div class="divide-y divide-border border border-border bg-background/50">
							{#each recentInstanceJobs as item (item.id)}
								{@const isSelected = inspectedJobId === item.last_job_id}
								<div
									class="flex flex-wrap items-center justify-between gap-2 px-3 py-2 {isSelected
										? 'bp-bus-row-linked'
										: ''}"
								>
									<div class="flex min-w-0 flex-1 flex-col gap-0.5">
										<div class="flex flex-wrap items-center gap-1.5">
											<a
												href={`/instances/${encodeURIComponent(item.id)}`}
												onclick={() => (fleetUi.activityOpen = false)}
												class="truncate text-xs font-medium text-foreground hover:text-primary"
											>
												{item.name}
											</a>
											<StatusBadge kind="instance" value={item.state} />
										</div>
										<span class="truncate font-mono text-[10px] text-muted-foreground">
											{item.last_job_id} · {formatRelativeTime(item.updated_at)}
										</span>
									</div>
									<div class="flex shrink-0 items-center gap-1.5">
										{#if item.last_job_id}
											<Button
												variant="outline"
												size="xs"
												class="min-h-8 sm:min-h-0"
												onclick={() => {
													inspectedJobId = item.last_job_id ?? null;
													inspectedInstanceName = item.name;
												}}
											>
												<span>{t('activity.inspectJob')}</span>
											</Button>
										{/if}
										<Button
											variant="ghost"
											size="icon-xs"
											href={`/instances/${encodeURIComponent(item.id)}`}
											onclick={() => (fleetUi.activityOpen = false)}
											aria-label={t('actions.viewDetails')}
										>
											<ArrowRightIcon class="size-3" />
										</Button>
									</div>
								</div>
							{/each}
						</div>
					{/if}
				</div>
			</div>
		</Sheet.Content>
	</Sheet.Root>

	<!-- Global Create Instance Command Sheet -->
	<CreateInstanceDialog
		bind:open={fleetUi.createDialogOpen}
		nodes={fleetQuery.data?.nodes ?? []}
		onCreated={handleInstanceCreated}
	/>
</Tooltip.Provider>
