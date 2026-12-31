<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { createQuery } from '@tanstack/svelte-query';
	import AlertCircleIcon from '@lucide/svelte/icons/alert-circle';
	import ArrowLeftIcon from '@lucide/svelte/icons/arrow-left';
	import CircleCheckIcon from '@lucide/svelte/icons/circle-check';
	import ExternalLinkIcon from '@lucide/svelte/icons/external-link';
	import RefreshCwIcon from '@lucide/svelte/icons/refresh-cw';
	import SearchXIcon from '@lucide/svelte/icons/search-x';
	import TriangleAlertIcon from '@lucide/svelte/icons/triangle-alert';
	import { toast } from 'svelte-sonner';
	import { formatApiError, isTerminalJobStatus } from '$lib/api/client';
	import { getFleetOptions } from '$lib/api/generated/@tanstack/svelte-query.gen';
	import type {
		InstanceResources,
		JobSummary,
		UpdateInstanceResourcesResponse
	} from '$lib/api/generated/types.gen';
	import Alert from '$lib/components/app/alert.svelte';
	import Button from '$lib/components/app/button.svelte';
	import CopyDigest from '$lib/components/app/copy-digest.svelte';
	import EmptyState from '$lib/components/app/empty-state.svelte';
	import Panel from '$lib/components/app/panel.svelte';
	import Skeleton from '$lib/components/app/skeleton.svelte';
	import Spinner from '$lib/components/app/spinner.svelte';
	import StatusBadge from '$lib/components/app/status-badge.svelte';
	import InstanceActionsBar from '$lib/components/patterns/instance-actions-bar.svelte';
	import JobStatusPanel from '$lib/components/patterns/job-status-panel.svelte';
	import {
		formatBytes,
		formatDesktopStatus,
		formatInstanceProfile,
		formatJobKind,
		formatNumber,
		formatOsFamily,
		formatPortMapping,
		formatRelativeTime,
		formatTimestamp
	} from '$lib/format';
	import { t } from '$lib/i18n';
	import { fleetActiveJob } from '$lib/state/active-job.svelte';

	const instanceId = $derived.by(() => {
		const raw = page.params.id ?? '';
		try {
			return decodeURIComponent(raw);
		} catch {
			return raw;
		}
	});

	const fleetQuery = createQuery(() => ({
		...getFleetOptions(),
		refetchInterval: 30_000
	}));
	const formattedError = $derived(fleetQuery.isError ? formatApiError(fleetQuery.error) : null);

	const instance = $derived(
		fleetQuery.data?.instances.find((item) => item.id === instanceId) ?? null
	);

	const hostNode = $derived(
		instance && fleetQuery.data
			? (fleetQuery.data.nodes.find((node) => node.id === instance.node_id) ?? null)
			: null
	);

	const hostNodeOsArch = $derived.by(() => {
		if (!hostNode) return '—';
		const pretty = hostNode.hardware?.os_pretty_name?.trim();
		const arch = hostNode.platform?.arch?.trim();
		if (pretty && arch) return `${pretty} (${arch})`;
		if (pretty) return pretty;
		if (hostNode.platform) {
			const os = formatOsFamily(hostNode.platform.os);
			return arch ? `${os} / ${arch}` : os;
		}
		return '—';
	});

	const hostNodeRuntimeVersion = $derived(
		hostNode ? (hostNode.platform?.runtime_version ?? hostNode.podman_version ?? '—') : '—'
	);

	const showDesktopCard = $derived(
		instance !== null && (instance.profile === 'desktop' || instance.desktop_status != null)
	);

	const desktopFormatted = $derived(
		instance ? formatDesktopStatus(instance.desktop_status, instance.profile) : null
	);

	const ports = $derived(instance?.ports ?? []);

	let trackedJob = $state<JobSummary | null>(null);
	let trackedForInstanceId = $state<string | null>(null);
	let deletedInstanceName = $state<string | null>(null);
	let deletedByArchive = $state(false);
	let savedResources = $state<InstanceResources | null>(null);
	let savedResourcesRevision = $state<number | null>(null);

	$effect(() => {
		if (trackedForInstanceId !== instanceId) {
			trackedForInstanceId = instanceId;
			trackedJob = null;
			deletedInstanceName = null;
			deletedByArchive = false;
			savedResources = null;
			savedResourcesRevision = null;
		}
	});

	const effectiveJobId = $derived(
		trackedJob?.id ?? (instance?.managed === true ? (instance.last_job_id ?? null) : null)
	);

	const isTrackedJobActive = $derived(
		trackedJob !== null && !isTerminalJobStatus(trackedJob.status)
	);

	function handleJobEnqueued(job: JobSummary) {
		trackedJob = job;
		if (job.kind === 'delete_instance' || job.kind === 'archive_instance') {
			deletedInstanceName = instance?.name ?? instanceId;
			deletedByArchive = job.kind === 'archive_instance';
		}
	}

	function handleJobChange(job: JobSummary) {
		if (trackedJob && trackedJob.id === job.id) {
			trackedJob = job;
		}
	}

	function handleResourcesUpdated(response: UpdateInstanceResourcesResponse) {
		savedResources = response.resources;
		savedResourcesRevision = response.instance.revision ?? null;
	}

	function handleJobTerminal(job: JobSummary) {
		if (trackedJob && trackedJob.id === job.id) {
			trackedJob = job;
		}
		if (job.status === 'succeeded') {
			if (job.kind === 'update_instance') {
				savedResources = null;
				savedResourcesRevision = null;
			}
			if (job.kind === 'delete_instance') {
				const targetName = instance?.name ?? deletedInstanceName ?? instanceId;
				deletedInstanceName = targetName;
				deletedByArchive = false;
				toast.success(t('toast.instanceDeleted', { name: targetName }), {
					description: t('toast.jobCompleted', { id: job.id })
				});
				void goto('/');
				return;
			}
			if (job.kind === 'archive_instance') {
				const targetName = instance?.name ?? deletedInstanceName ?? instanceId;
				deletedInstanceName = targetName;
				deletedByArchive = true;
				fleetActiveJob.set({ job, instanceName: targetName });
				toast.success(t('toast.instanceArchived', { name: targetName }), {
					description: t('toast.jobCompleted', { id: job.id })
				});
				void goto('/');
				return;
			}
			toast.success(t('toast.jobSucceeded', { kind: formatJobKind(job.kind) }), {
				description: t('toast.jobCompleted', { id: job.id })
			});
		} else if (job.status === 'failed') {
			toast.error(t('toast.jobFailed', { kind: formatJobKind(job.kind) }), {
				description: job.error ?? t('toast.jobFailedFallback', { id: job.id })
			});
		}
	}
</script>

<svelte:head>
	<title>
		{instance
			? t('title.instanceDetail', { name: instance.name })
			: t('title.instanceDetailFallback')}
	</title>
</svelte:head>

<div class="flex min-w-0 flex-col gap-6">
	{#if fleetQuery.isPending && !fleetQuery.data}
		<div class="flex flex-col gap-3">
			<Skeleton class="h-4 w-20" />
			<Skeleton class="h-8 w-56" />
			<Skeleton class="h-24 w-full" />
			<div class="grid grid-cols-1 gap-4 lg:grid-cols-3">
				<Skeleton class="h-64 w-full lg:col-span-2" />
				<Skeleton class="h-48 w-full" />
			</div>
		</div>
	{:else if fleetQuery.isError && formattedError}
		<Alert
			variant="destructive"
			title={formattedError.code
				? t('fleet.loadErrorTitleWithCode', { code: formattedError.code })
				: t('fleet.loadErrorTitle')}
			description={formattedError.message}
		>
			{#snippet icon()}
				<AlertCircleIcon />
			{/snippet}
			{#if formattedError.details}
				<p class="mt-1 break-all font-mono text-[11px]">{formattedError.details}</p>
			{/if}
			{#snippet action()}
				<Button variant="outline" size="sm" onclick={() => fleetQuery.refetch()}>
					{t('common.retry')}
				</Button>
			{/snippet}
		</Alert>
	{:else if !instance}
		{#if deletedInstanceName || trackedJob?.kind === 'delete_instance' || trackedJob?.kind === 'archive_instance'}
			<div class="flex flex-col gap-4">
				{#if trackedJob && (!isTerminalJobStatus(trackedJob.status) || trackedJob.kind === 'archive_instance')}
					<JobStatusPanel
						jobId={trackedJob.id}
						initialJob={trackedJob}
						title={t('jobPanel.titleActive')}
						notifyOnTerminal={!isTerminalJobStatus(trackedJob.status)}
						onJobChange={handleJobChange}
						onTerminal={handleJobTerminal}
					/>
				{/if}
				<EmptyState
					title={deletedByArchive || trackedJob?.kind === 'archive_instance'
						? t('detail.archived.title')
						: t('detail.deleted.title')}
					description={deletedByArchive || trackedJob?.kind === 'archive_instance'
						? t('detail.archived.description', {
								name: deletedInstanceName ?? instanceId
							})
						: t('detail.deleted.description', {
								name: deletedInstanceName ?? instanceId
							})}
				>
					{#snippet icon()}
						<CircleCheckIcon />
					{/snippet}
					{#snippet actions()}
						<Button variant="outline" size="default" href="/">
							<ArrowLeftIcon class="size-3.5" />
							<span>{t('common.backToFleet')}</span>
						</Button>
					{/snippet}
				</EmptyState>
			</div>
		{:else}
			<EmptyState
				title={t('detail.notFound.title')}
				description={t('detail.notFound.description', { id: instanceId })}
			>
				{#snippet icon()}
					<SearchXIcon />
				{/snippet}
				{#snippet actions()}
					<Button variant="outline" size="default" href="/">
						<ArrowLeftIcon class="size-3.5" />
						<span>{t('common.backToFleet')}</span>
					</Button>
				{/snippet}
			</EmptyState>
		{/if}
	{:else}
		<!-- Header -->
		<div class="flex flex-col gap-2">
			<div>
				<a
					href="/"
					class="bp-transition inline-flex items-center gap-1.5 text-xs text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
				>
					<ArrowLeftIcon class="size-3.5" />
					<span>{t('instanceDetail.backToFleet')}</span>
				</a>
			</div>

			<div class="flex flex-wrap items-start justify-between gap-3">
				<div class="flex min-w-0 flex-col gap-1">
					<div class="flex min-w-0 flex-wrap items-center gap-2">
						<h1 class="break-words text-2xl font-semibold tracking-tight text-foreground">
							{instance.name}
						</h1>
						<StatusBadge kind="managed" value={Boolean(instance.managed)} />
						<StatusBadge kind="instance" value={instance.state} />
						<StatusBadge kind="health" value={instance.health} />
					</div>

					<div class="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-muted-foreground">
						<a
							href={`/nodes/${encodeURIComponent(instance.node_id)}`}
							class="font-medium text-foreground underline-offset-2 outline-none hover:underline focus-visible:ring-2 focus-visible:ring-ring"
						>
							{hostNode?.name ?? instance.node_id}
						</a>
						<span aria-hidden="true">·</span>
						<span>{formatInstanceProfile(instance.profile)}</span>
						<span aria-hidden="true">·</span>
						<span class="tabular-nums" title={formatTimestamp(instance.updated_at)}>
							{t('instanceDetail.updated', {
								relative: formatRelativeTime(instance.updated_at)
							})}
						</span>
					</div>
				</div>

				<Button
					variant="outline"
					size="default"
					disabled={fleetQuery.isFetching}
					onclick={() => fleetQuery.refetch()}
				>
					{#if fleetQuery.isFetching}
						<Spinner class="size-3.5" />
					{:else}
						<RefreshCwIcon class="size-3.5" />
					{/if}
					<span>{t('common.refresh')}</span>
				</Button>
			</div>
		</div>

		<!-- Lifecycle actions -->
		<InstanceActionsBar
			{instance}
			hostNodeOffline={hostNode?.status === 'offline'}
			busy={isTrackedJobActive}
			{savedResources}
			onJobEnqueued={handleJobEnqueued}
			onResourcesUpdated={handleResourcesUpdated}
		/>

		{#if hostNode?.status === 'offline'}
			<Alert
				variant="destructive"
				title={t('detail.offlineNode.title')}
				description={t('detail.offlineNode.description', {
					name: hostNode.name,
					timestamp: formatTimestamp(hostNode.last_seen_at)
				})}
			>
				{#snippet icon()}
					<TriangleAlertIcon />
				{/snippet}
			</Alert>
		{/if}

		<!-- Active / latest durable job -->
		{#if effectiveJobId}
			<JobStatusPanel
				jobId={effectiveJobId}
				initialJob={trackedJob}
				title={trackedJob ? t('jobPanel.titleActive') : t('jobPanel.titleLatest')}
				notifyOnTerminal={trackedJob !== null && trackedJob.id === effectiveJobId}
				onJobChange={handleJobChange}
				onTerminal={handleJobTerminal}
			/>
		{/if}

		<!-- Detail cards -->
		<div class="grid min-w-0 grid-cols-1 gap-4 lg:grid-cols-3">
			<div class="flex min-w-0 flex-col gap-4 lg:col-span-2">
				<!-- Overview -->
				<Panel title={t('instanceDetail.overview.title')}>
					<dl
						class="grid grid-cols-1 gap-x-6 gap-y-2.5 text-xs sm:grid-cols-[minmax(8rem,auto)_1fr]"
					>
						<dt class="text-muted-foreground">{t('instanceDetail.overview.image')}</dt>
						<dd class="min-w-0 break-all font-mono text-foreground">{instance.image}</dd>

						<dt class="text-muted-foreground">{t('instanceDetail.overview.profile')}</dt>
						<dd class="min-w-0 text-foreground">
							{formatInstanceProfile(instance.profile)}
						</dd>

						<dt class="text-muted-foreground">{t('instanceDetail.overview.version')}</dt>
						<dd class="min-w-0">
							{#if instance.version?.trim()}
								<span class="font-mono text-foreground">{instance.version.trim()}</span>
							{:else}
								<span class="text-muted-foreground">{t('runtime.versionUnknown')}</span>
							{/if}
						</dd>

						<dt class="text-muted-foreground">{t('instanceDetail.overview.digest')}</dt>
						<dd class="min-w-0">
							<CopyDigest digest={instance.image_digest} />
						</dd>

						<dt class="text-muted-foreground">{t('instanceDetail.overview.imageCreated')}</dt>
						<dd class="min-w-0 tabular-nums">
							{#if instance.image_created_at}
								<span class="text-foreground" title={formatTimestamp(instance.image_created_at)}>
									{formatTimestamp(instance.image_created_at)}
								</span>
								<span class="text-muted-foreground">
									({formatRelativeTime(instance.image_created_at)})
								</span>
							{:else}
								<span class="text-muted-foreground">{t('runtime.createdUnknown')}</span>
							{/if}
						</dd>

						<dt class="text-muted-foreground">{t('instanceDetail.overview.ports')}</dt>
						<dd class="min-w-0">
							{#if ports.length > 0}
								<div class="flex flex-wrap gap-1.5">
									{#each ports as port, idx (`${port.container_port}-${port.protocol}-${port.host_port ?? ''}-${idx}`)}
										<span
											class="inline-flex border border-border bg-muted/40 px-1.5 py-0.5 font-mono text-[11px] text-foreground tabular-nums"
										>
											{formatPortMapping(port)}
										</span>
									{/each}
								</div>
							{:else}
								<span class="text-muted-foreground">{t('common.noneReported')}</span>
							{/if}
						</dd>

						<dt class="text-muted-foreground">{t('instanceDetail.overview.url')}</dt>
						<dd class="min-w-0">
							{#if instance.url}
								<a
									href={instance.url}
									target="_blank"
									rel="noopener noreferrer"
									class="bp-transition inline-flex max-w-full items-center gap-1 break-all font-mono text-foreground underline decoration-border underline-offset-2 outline-none hover:text-primary hover:decoration-primary focus-visible:ring-2 focus-visible:ring-ring"
								>
									<span>{instance.url}</span>
									<ExternalLinkIcon class="size-3 shrink-0" />
								</a>
							{:else}
								<span class="text-muted-foreground">—</span>
							{/if}
						</dd>

						<dt class="text-muted-foreground">{t('instanceDetail.overview.revision')}</dt>
						<dd
							class="min-w-0 tabular-nums {instance.managed === true
								? 'font-mono text-foreground'
								: 'text-muted-foreground'}"
						>
							{instance.managed === true
								? `r${instance.revision ?? 0}`
								: t('detail.meta.revisionUnmanaged')}
						</dd>

						<dt class="text-muted-foreground">{t('instanceDetail.overview.lastUpdated')}</dt>
						<dd class="min-w-0 tabular-nums" title={formatTimestamp(instance.updated_at)}>
							<span class="text-foreground">{formatTimestamp(instance.updated_at)}</span>
							<span class="text-muted-foreground">
								({formatRelativeTime(instance.updated_at)})
							</span>
						</dd>
					</dl>
				</Panel>

				<!-- Saved resource limits (visible readback after Edit resources) -->
				{#if savedResources}
					<Panel
						title={t('instanceDetail.resources.title')}
						description={t('instanceDetail.resources.desc', {
							revision: formatNumber(savedResourcesRevision ?? instance.revision ?? 0)
						})}
					>
						<dl
							class="grid grid-cols-1 gap-x-6 gap-y-2 text-xs sm:grid-cols-[minmax(8rem,auto)_1fr]"
						>
							<dt class="text-muted-foreground">{t('runtime.resources.memory')}</dt>
							<dd class="min-w-0 font-mono text-foreground tabular-nums">
								{formatBytes(savedResources.memory_bytes)}
							</dd>

							<dt class="text-muted-foreground">{t('runtime.resources.cpus')}</dt>
							<dd class="min-w-0 font-mono text-foreground tabular-nums">
								{savedResources.cpus != null
									? t('runtime.resources.cpusValue', {
											count: formatNumber(savedResources.cpus, {
												maximumFractionDigits: 2
											})
										})
									: '—'}
							</dd>

							<dt class="text-muted-foreground">{t('runtime.resources.shm')}</dt>
							<dd class="min-w-0 font-mono text-foreground tabular-nums">
								{formatBytes(savedResources.shm_bytes)}
							</dd>

							<dt class="text-muted-foreground">{t('runtime.resources.pids')}</dt>
							<dd class="min-w-0 font-mono text-foreground tabular-nums">
								{savedResources.pids_limit != null
									? formatNumber(savedResources.pids_limit)
									: '—'}
							</dd>

							{#if savedResources.disk_bytes != null}
								<dt class="text-muted-foreground">{t('instanceDetail.resources.disk')}</dt>
								<dd class="min-w-0 font-mono text-foreground tabular-nums">
									{formatBytes(savedResources.disk_bytes)}
								</dd>
							{/if}
						</dl>
					</Panel>
				{/if}
			</div>

			<div class="flex min-w-0 flex-col gap-4">
				<!-- Host node -->
				<Panel title={t('instanceDetail.hostNode.title')}>
					{#if hostNode}
						<dl class="grid grid-cols-[minmax(6.5rem,auto)_1fr] gap-x-4 gap-y-2.5 text-xs">
							<dt class="text-muted-foreground">{t('instanceDetail.hostNode.name')}</dt>
							<dd class="min-w-0">
								<a
									href={`/nodes/${encodeURIComponent(hostNode.id)}`}
									class="font-medium text-foreground underline-offset-2 outline-none hover:underline focus-visible:ring-2 focus-visible:ring-ring"
								>
									{hostNode.name}
								</a>
							</dd>

							<dt class="text-muted-foreground">{t('instanceDetail.hostNode.status')}</dt>
							<dd class="min-w-0">
								<StatusBadge kind="node" value={hostNode.status} />
							</dd>

							<dt class="text-muted-foreground">{t('instanceDetail.hostNode.osArch')}</dt>
							<dd class="min-w-0 break-words text-foreground">{hostNodeOsArch}</dd>

							<dt class="text-muted-foreground">{t('instanceDetail.hostNode.runtime')}</dt>
							<dd class="min-w-0 break-all font-mono text-foreground">
								{hostNodeRuntimeVersion}
							</dd>
						</dl>
					{:else}
						<div class="flex flex-col gap-2 text-xs">
							<a
								href={`/nodes/${encodeURIComponent(instance.node_id)}`}
								class="break-all font-mono text-foreground underline-offset-2 outline-none hover:underline focus-visible:ring-2 focus-visible:ring-ring"
							>
								{instance.node_id}
							</a>
							<p class="text-muted-foreground">
								{t('detail.nodeMissing.desc', { nodeId: instance.node_id })}
							</p>
						</div>
					{/if}
				</Panel>

				<!-- Desktop & computer-use (only for desktop profile or when desktop_status exists) -->
				{#if showDesktopCard}
					{@const ds = instance.desktop_status}
					<Panel title={t('instanceDetail.desktop.title')}>
						{#snippet actions()}
							<StatusBadge
								kind="desktop"
								value={instance.desktop_status}
								profile={instance.profile}
								compact
							/>
						{/snippet}
						<dl class="grid grid-cols-[minmax(7rem,auto)_1fr] gap-x-4 gap-y-2.5 text-xs">
							<dt class="text-muted-foreground">{t('instanceDetail.desktop.available')}</dt>
							<dd class="min-w-0 text-foreground">
								{#if ds}
									{ds.available
										? t('instanceDetail.desktop.yes')
										: t('instanceDetail.desktop.no')}
								{:else}
									<span class="text-muted-foreground">{t('common.unknown')}</span>
								{/if}
							</dd>

							<dt class="text-muted-foreground">
								{t('instanceDetail.desktop.computerUseReady')}
							</dt>
							<dd class="min-w-0 text-foreground">
								{#if ds}
									{ds.computer_use_ready
										? t('instanceDetail.desktop.yes')
										: t('instanceDetail.desktop.no')}
								{:else}
									<span class="text-muted-foreground">{t('common.unknown')}</span>
								{/if}
							</dd>

							<dt class="text-muted-foreground">{t('instanceDetail.desktop.display')}</dt>
							<dd class="min-w-0 break-all font-mono text-foreground">
								{ds?.display?.trim() || '—'}
							</dd>

							<dt class="text-muted-foreground">{t('instanceDetail.desktop.detail')}</dt>
							<dd class="min-w-0 break-words text-muted-foreground">
								{ds?.detail?.trim() || desktopFormatted?.label || '—'}
							</dd>
						</dl>
					</Panel>
				{/if}
			</div>
		</div>
	{/if}
</div>
