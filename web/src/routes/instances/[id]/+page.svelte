<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { createQuery } from '@tanstack/svelte-query';
	import { createColumnHelper, renderSnippet } from '@tanstack/svelte-table';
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
		PortMapping,
		UpdateInstanceResourcesResponse
	} from '$lib/api/generated/types.gen';
	import Alert from '$lib/components/app/alert.svelte';
	import Badge from '$lib/components/app/badge.svelte';
	import Button from '$lib/components/app/button.svelte';
	import CopyDigest from '$lib/components/app/copy-digest.svelte';
	import DataTable, {
		type BackplaneTableFeatures
	} from '$lib/components/app/data-table.svelte';
	import EmptyState from '$lib/components/app/empty-state.svelte';
	import MetadataGrid, { type MetadataItem } from '$lib/components/app/metadata-grid.svelte';
	import Panel from '$lib/components/app/panel.svelte';
	import Skeleton from '$lib/components/app/skeleton.svelte';
	import Spinner from '$lib/components/app/spinner.svelte';
	import StatusBadge from '$lib/components/app/status-badge.svelte';
	import StatusLed from '$lib/components/app/status-led.svelte';
	import * as Tabs from '$lib/components/app/tabs/index.js';
	import InstanceActionsBar from '$lib/components/patterns/instance-actions-bar.svelte';
	import JobStatusPanel from '$lib/components/patterns/job-status-panel.svelte';
	import {
		detectVersionDrift,
		extractPrimaryPort,
		formatBytes,
		formatDesiredState,
		formatDesktopStatus,
		formatHealthStatus,
		formatInstanceProfile,
		formatInstanceState,
		formatJobKind,
		formatNodeSlotNumber,
		formatNumber,
		formatOsFamily,
		formatPortMapping,
		formatRelativeTime,
		formatRuntimeKind,
		formatSupportTier,
		formatTimestamp,
		formatVersionDriftReason,
		type SemanticTone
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

	const fleetQuery = createQuery(() => getFleetOptions());
	const formattedError = $derived(fleetQuery.isError ? formatApiError(fleetQuery.error) : null);

	const instance = $derived(
		fleetQuery.data?.instances.find((item) => item.id === instanceId) ?? null
	);

	const hostNodeIndex = $derived(
		instance && fleetQuery.data
			? fleetQuery.data.nodes.findIndex((node) => node.id === instance.node_id)
			: -1
	);

	const hostNode = $derived(
		hostNodeIndex >= 0 && fleetQuery.data ? (fleetQuery.data.nodes[hostNodeIndex] ?? null) : null
	);

	const hostNodeSlot = $derived(hostNodeIndex >= 0 ? formatNodeSlotNumber(hostNodeIndex) : null);

	const instanceDrift = $derived(
		instance && fleetQuery.data
			? detectVersionDrift(instance, fleetQuery.data.instances)
			: null
	);

	const desktopFormatted = $derived(
		instance ? formatDesktopStatus(instance.desktop_status, instance.profile) : null
	);

	const primaryPort = $derived(extractPrimaryPort(instance?.ports));

	const instanceLed = $derived.by((): { tone: SemanticTone; pulse: boolean } => {
		if (!instance) return { tone: 'muted', pulse: false };
		switch (instance.state) {
			case 'running':
				return instance.health === 'unhealthy'
					? { tone: 'error', pulse: true }
					: { tone: 'ok', pulse: true };
			case 'degraded':
			case 'provisioning':
			case 'deleting':
				return { tone: 'warn', pulse: true };
			case 'failed':
				return { tone: 'error', pulse: false };
			case 'pending':
			case 'stopped':
				return { tone: 'muted', pulse: false };
		}
	});

	let activeTab = $state('overview');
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

	const formattedPortsSummary = $derived(
		instance?.ports && instance.ports.length > 0
			? instance.ports.map(formatPortMapping).join(', ')
			: null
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

	const portColumnHelper = createColumnHelper<BackplaneTableFeatures, PortMapping>();
	const portColumns = $derived([
		portColumnHelper.accessor('container_port', {
			header: t('detail.ports.col.containerPort'),
			cell: (info) => renderSnippet(monoCell, { value: String(info.getValue()) })
		}),
		portColumnHelper.accessor((row) => row.host_ip ?? '—', {
			id: 'host_ip',
			header: t('detail.ports.col.hostBindIp'),
			cell: (info) => renderSnippet(monoCell, { value: info.getValue() })
		}),
		portColumnHelper.accessor((row) => (row.host_port != null ? String(row.host_port) : '—'), {
			id: 'host_port',
			header: t('detail.ports.col.hostPort'),
			cell: (info) => renderSnippet(monoCell, { value: info.getValue() })
		}),
		portColumnHelper.accessor('protocol', {
			header: t('detail.ports.col.protocol'),
			cell: (info) => renderSnippet(monoCell, { value: info.getValue().toUpperCase() })
		}),
		portColumnHelper.display({
			id: 'mapping',
			header: t('detail.ports.col.mapping'),
			cell: (info) => renderSnippet(monoCell, { value: formatPortMapping(info.row.original) })
		})
	]);

	const runtimeMetadata = $derived.by((): MetadataItem[] => {
		if (!instance) return [];
		return [
			{
				label: t('runtime.meta.profile'),
				render: profileMetaValue
			},
			{
				label: t('runtime.meta.version'),
				render: versionMetaValue
			},
			{
				label: t('runtime.meta.image'),
				value: instance.image,
				mono: true
			},
			{
				label: t('runtime.meta.digest'),
				render: digestMetaValue
			},
			{
				label: t('runtime.meta.imageCreated'),
				value: instance.image_created_at
					? `${formatTimestamp(instance.image_created_at)} (${formatRelativeTime(instance.image_created_at)})`
					: t('runtime.createdUnknown')
			},
			{
				label: t('runtime.meta.desktopStatus'),
				render: desktopMetaValue
			},
			{
				label: t('runtime.meta.versionDrift'),
				render: driftMetaValue
			}
		];
	});

	const savedResourcesMetadata = $derived.by((): MetadataItem[] => {
		if (!savedResources) return [];
		return [
			{
				label: t('runtime.resources.memory'),
				value: formatBytes(savedResources.memory_bytes),
				mono: true
			},
			{
				label: t('runtime.resources.cpus'),
				value:
					savedResources.cpus != null
						? t('runtime.resources.cpusValue', {
								count: formatNumber(savedResources.cpus, { maximumFractionDigits: 2 })
							})
						: '—',
				mono: true
			},
			{
				label: t('runtime.resources.shm'),
				value: formatBytes(savedResources.shm_bytes),
				mono: true
			},
			{
				label: t('runtime.resources.pids'),
				value:
					savedResources.pids_limit != null ? formatNumber(savedResources.pids_limit) : '—',
				mono: true
			}
		];
	});

	const instanceMetadata = $derived.by((): MetadataItem[] => {
		if (!instance) return [];
		return [
			{ label: t('detail.meta.instanceId'), value: instance.id, mono: true },
			{ label: t('detail.meta.containerName'), value: instance.name, mono: true },
			{
				label: t('detail.meta.ownership'),
				value:
					instance.managed === true
						? t('detail.meta.ownershipManaged')
						: t('detail.meta.ownershipDiscovered')
			},
			{
				label: t('detail.meta.state'),
				value: `${formatInstanceState(instance.state)} / ${formatHealthStatus(instance.health)}`
			},
			{
				label: t('detail.meta.desiredState'),
				value: formatDesiredState(instance.desired_state)
			},
			{
				label: t('detail.meta.revision'),
				value:
					instance.managed === true
						? `r${instance.revision ?? 0}`
						: t('detail.meta.revisionUnmanaged'),
				mono: instance.managed === true
			},
			{
				label: t('detail.meta.lastJobId'),
				value: instance.last_job_id ?? '—',
				mono: Boolean(instance.last_job_id)
			},
			{ label: t('detail.meta.image'), value: instance.image, mono: true },
			{
				label: t('detail.meta.hostNode'),
				value: hostNode ? `${hostNode.name} (${instance.node_id})` : instance.node_id,
				mono: !hostNode
			},
			{
				label: t('detail.meta.externalUrl'),
				value: instance.url ?? '—',
				href: instance.url ?? null,
				mono: Boolean(instance.url)
			},
			{
				label: t('detail.meta.publishedPorts'),
				value: formattedPortsSummary ?? t('common.noneReported'),
				mono: Boolean(formattedPortsSummary)
			},
			{ label: t('detail.meta.runtimeStatus'), value: instance.status_text ?? '—' },
			{
				label: t('detail.meta.lastUpdated'),
				value: `${formatTimestamp(instance.updated_at)} (${formatRelativeTime(instance.updated_at)})`
			}
		];
	});

	const nodeMetadata = $derived.by((): MetadataItem[] => {
		if (!hostNode) return [];
		const platform = hostNode.platform;
		return [
			{ label: t('detail.node.name'), value: hostNode.name },
			{ label: t('detail.node.id'), value: hostNode.id, mono: true },
			{ label: t('detail.node.agentVersion'), value: hostNode.agent_version, mono: true },
			{
				label: t('detail.node.runtimeVersion'),
				value: platform?.runtime_version ?? hostNode.podman_version ?? '—',
				mono: true
			},
			{
				label: t('detail.node.cpuThreads'),
				value: t('detail.node.cpuValue', { count: formatNumber(hostNode.cpu_count) })
			},
			{ label: t('detail.node.memoryTotal'), value: formatBytes(hostNode.memory_total_bytes) },
			{
				label: t('detail.node.diskAvailable'),
				value: formatBytes(hostNode.disk_available_bytes)
			},
			{
				label: t('detail.node.lastHeartbeat'),
				value: `${formatTimestamp(hostNode.last_seen_at)} (${formatRelativeTime(hostNode.last_seen_at)})`
			}
		];
	});

	const platformMetadata = $derived.by((): MetadataItem[] => {
		const platform = hostNode?.platform;
		if (!platform) return [];
		return [
			{ label: t('detail.platform.os'), value: formatOsFamily(platform.os) },
			{ label: t('detail.platform.arch'), value: platform.arch, mono: true },
			{ label: t('detail.platform.tier'), value: formatSupportTier(platform.tier) },
			{
				label: t('detail.platform.activeRuntime'),
				value: formatRuntimeKind(platform.runtime_kind)
			},
			{
				label: t('detail.platform.supportedRuntimes'),
				value:
					platform.runtime_kinds && platform.runtime_kinds.length > 0
						? platform.runtime_kinds.map((k) => formatRuntimeKind(k)).join(', ')
						: '—'
			},
			{ label: t('detail.platform.serviceManager'), value: platform.service_manager, mono: true },
			{ label: t('detail.platform.ingressConnector'), value: platform.ingress_kind, mono: true },
			{
				label: t('detail.platform.botScreen'),
				value:
					platform.supports_bot_screen === undefined
						? '—'
						: platform.supports_bot_screen
							? t('detail.platform.botScreenSupported')
							: t('common.notReported')
			}
		];
	});
</script>

{#snippet monoCell({ value }: { value: string })}
	<span class="font-mono text-[11px]">{value}</span>
{/snippet}

{#snippet profileMetaValue()}
	{#if instance}
		<div class="flex flex-wrap items-center gap-1.5">
			<StatusBadge kind="profile" value={instance.profile} />
		</div>
	{/if}
{/snippet}

{#snippet versionMetaValue()}
	{#if instance}
		{@const versionText = instance.version?.trim() || null}
		<div class="flex flex-wrap items-center gap-1.5">
			<span class="font-mono {versionText ? 'text-foreground' : 'text-muted-foreground'}">
				{versionText ?? t('runtime.versionUnknown')}
			</span>
			{#if instanceDrift}
				<StatusBadge kind="drift" title={formatVersionDriftReason(instanceDrift)} />
			{/if}
		</div>
	{/if}
{/snippet}

{#snippet digestMetaValue()}
	{#if instance}
		<CopyDigest digest={instance.image_digest} />
	{/if}
{/snippet}

{#snippet desktopMetaValue()}
	{#if instance && desktopFormatted}
		<div class="flex flex-col gap-1">
			<div class="flex flex-wrap items-center gap-1.5">
				<StatusBadge
					kind="desktop"
					value={instance.desktop_status}
					profile={instance.profile}
				/>
				{#if desktopFormatted.display}
					<span class="font-mono text-[11px] text-muted-foreground">
						{t('runtime.desktop.display', { display: desktopFormatted.display })}
					</span>
				{/if}
			</div>
			{#if desktopFormatted.detail}
				<span class="text-[11px] text-muted-foreground">{desktopFormatted.detail}</span>
			{/if}
		</div>
	{/if}
{/snippet}

{#snippet driftMetaValue()}
	{#if instance}
		{#if instanceDrift}
			<div class="flex flex-col gap-1">
				<div class="flex flex-wrap items-center gap-1.5">
					<StatusBadge kind="drift" />
				</div>
				<span class="text-[11px] text-muted-foreground">
					{formatVersionDriftReason(instanceDrift)}
				</span>
			</div>
		{:else if instance.version?.trim()}
			<span class="text-muted-foreground">{t('runtime.drift.none')}</span>
		{:else}
			<span class="text-muted-foreground">{t('runtime.drift.unknown')}</span>
		{/if}
	{/if}
{/snippet}

<svelte:head>
	<title>
		{instance
			? t('title.instanceDetail', { name: instance.name })
			: t('title.instanceDetailFallback')}
	</title>
</svelte:head>

<div class="flex min-w-0 flex-col gap-4">
	<!-- Device Panel Faceplate Header -->
	<section class="min-w-0 border border-border bg-card">
		<div
			class="flex flex-wrap items-center justify-between gap-2 border-b border-border bg-background/70 px-3 py-2"
		>
			<div class="flex min-w-0 flex-wrap items-center gap-2">
				<Button
					variant="outline"
					size="xs"
					href="/"
					class="min-h-8 font-mono text-[10px] uppercase tracking-[0.05em] sm:min-h-0 sm:h-6"
				>
					<ArrowLeftIcon class="size-3" />
					<span>{t('common.fleet')}</span>
				</Button>
				<span class="bp-kicker">
					{hostNodeSlot ? `${t('bus.nodeSlot', { slot: hostNodeSlot })} // ` : ''}{primaryPort != null
						? `${t('bus.portTag', { port: primaryPort })} // `
						: ''}{t('detail.deviceKicker')}
				</span>
			</div>

			<div class="flex shrink-0 items-center gap-2">
				{#if instance?.url}
					<Button
						variant="outline"
						size="xs"
						class="min-h-8 font-mono text-[10px] uppercase tracking-[0.04em] sm:min-h-0 sm:h-6"
						href={instance.url}
						target="_blank"
						rel="noopener noreferrer"
					>
						<span>{t('common.openUrl')}</span>
						<ExternalLinkIcon class="size-3" />
					</Button>
				{/if}
				<Button
					variant="outline"
					size="xs"
					class="min-h-8 font-mono text-[10px] uppercase tracking-[0.04em] sm:min-h-0 sm:h-6"
					disabled={fleetQuery.isFetching}
					onclick={() => fleetQuery.refetch()}
				>
					{#if fleetQuery.isFetching}
						<Spinner class="size-3" />
					{:else}
						<RefreshCwIcon class="size-3" />
					{/if}
					<span>{t('common.refresh')}</span>
				</Button>
			</div>
		</div>

		<div class="flex flex-col gap-3 px-3.5 py-3.5">
			{#if instance}
				<div class="flex flex-col gap-2 sm:flex-row sm:flex-wrap sm:items-center sm:justify-between">
					<div class="flex min-w-0 items-center gap-2.5">
						<span
							class="flex size-8 shrink-0 items-center justify-center border border-border bg-background"
						>
							<StatusLed tone={instanceLed.tone} pulse={instanceLed.pulse} size="md" />
						</span>
						<div class="flex min-w-0 flex-col">
							<h1 class="break-words text-lg font-semibold leading-tight tracking-tight text-foreground sm:text-xl">
								{instance.name}
							</h1>
							<span class="break-all font-mono text-[11px] text-muted-foreground">
								{instance.id}
							</span>
						</div>
					</div>

					<div class="flex flex-wrap items-center gap-1.5">
						<StatusBadge kind="managed" value={Boolean(instance.managed)} />
						<StatusBadge kind="profile" value={instance.profile} />
						<StatusBadge kind="instance" value={instance.state} />
						<StatusBadge kind="health" value={instance.health} />
						{#if instanceDrift}
							<StatusBadge kind="drift" title={formatVersionDriftReason(instanceDrift)} />
						{/if}
					</div>
				</div>
			{:else}
				<h1 class="text-base font-semibold tracking-tight text-foreground">
					{t('detail.titleFallback')}
				</h1>
			{/if}
		</div>

		<!-- Spec Rail (only when instance resolved) -->
		{#if instance}
			<div
				class="grid grid-cols-1 gap-px border-t border-border bg-border sm:grid-cols-2 xl:grid-cols-5"
			>
				<!-- Spec 1: Host Node -->
				<div class="flex min-w-0 flex-col gap-1 bg-background/70 p-3">
					<span class="bp-kicker">{t('detail.specRail.host')}</span>
					<div class="flex min-w-0 flex-wrap items-center gap-1.5">
						{#if hostNodeSlot}
							<span
								class="border border-border bg-card px-1 py-0 font-mono text-[9px] text-muted-foreground"
							>
								{t('bus.nodeSlot', { slot: hostNodeSlot })}
							</span>
						{/if}
						<span class="truncate text-xs font-medium text-foreground">
							{hostNode?.name ?? instance.node_id}
						</span>
						{#if hostNode}
							<StatusBadge kind="node" value={hostNode.status} />
						{/if}
					</div>
					<span class="truncate font-mono text-[10px] text-muted-foreground" title={instance.node_id}>
						{instance.node_id}
					</span>
				</div>

				<!-- Spec 2: Profile & Hermes Version -->
				<div class="flex min-w-0 flex-col gap-1 bg-background/70 p-3">
					<span class="bp-kicker">{t('detail.specRail.runtime')}</span>
					<div class="flex min-w-0 flex-wrap items-center gap-1.5 font-mono text-xs">
						<span class="font-medium text-foreground">
							{formatInstanceProfile(instance.profile)} · {instance.version?.trim() ||
								t('runtime.versionUnknown')}
						</span>
						<span class="text-[10px] text-muted-foreground">
							{instance.managed === true
								? `r${instance.revision ?? 0} · ${formatDesiredState(instance.desired_state)}`
								: t('detail.summary.readOnly')}
						</span>
					</div>
					<span class="truncate font-mono text-[10px] text-muted-foreground" title={instance.image}>
						{instance.image}
					</span>
				</div>

				<!-- Spec 3: Image Digest & Created -->
				<div class="flex min-w-0 flex-col gap-1 bg-background/70 p-3">
					<span class="bp-kicker">{t('detail.specRail.digest')}</span>
					<div class="min-w-0">
						<CopyDigest digest={instance.image_digest} />
					</div>
					<span
						class="truncate font-mono text-[10px] text-muted-foreground tabular-nums"
						title={formatTimestamp(instance.image_created_at)}
					>
						{instance.image_created_at
							? formatRelativeTime(instance.image_created_at)
							: t('runtime.createdUnknown')}
					</span>
				</div>

				<!-- Spec 4: Port / Host Endpoint -->
				<div class="flex min-w-0 flex-col gap-1 bg-background/70 p-3">
					<span class="bp-kicker">{t('detail.specRail.endpoint')}</span>
					{#if instance.url}
						<a
							href={instance.url}
							target="_blank"
							rel="noopener noreferrer"
							class="bp-transition inline-flex min-w-0 items-center gap-1 truncate font-mono text-[11px] text-foreground underline decoration-border underline-offset-2 hover:text-primary hover:decoration-primary"
							title={instance.url}
						>
							<span class="truncate">{instance.url}</span>
							<ExternalLinkIcon class="size-3 shrink-0" />
						</a>
					{:else if formattedPortsSummary}
						<span
							class="truncate font-mono text-[11px] text-foreground"
							title={formattedPortsSummary}
						>
							{formattedPortsSummary}
						</span>
					{:else}
						<span class="font-mono text-[11px] text-muted-foreground">—</span>
					{/if}
					{#if formattedPortsSummary && instance.url}
						<span
							class="truncate font-mono text-[10px] text-muted-foreground"
							title={formattedPortsSummary}
						>
							{formattedPortsSummary}
						</span>
					{:else if primaryPort != null}
						<span class="font-mono text-[10px] text-muted-foreground">
							{t('bus.portTag', { port: primaryPort })}
						</span>
					{/if}
				</div>

				<!-- Spec 5: Resources & Last Updated -->
				<div class="flex min-w-0 flex-col gap-1 bg-background/70 p-3 tabular-nums sm:col-span-2 xl:col-span-1">
					<span class="bp-kicker">{t('detail.specRail.resources')}</span>
					{#if savedResources}
						<span class="truncate font-mono text-[11px] bp-signal-text">
							{t('detail.resources.savedShort', {
								mem: formatBytes(savedResources.memory_bytes),
								cpus:
									savedResources.cpus != null
										? formatNumber(savedResources.cpus, { maximumFractionDigits: 2 })
										: '—'
							})}
						</span>
					{:else}
						<span class="truncate font-mono text-[11px] text-foreground">
							{formatRelativeTime(instance.updated_at)}
						</span>
					{/if}
					<span
						class="truncate font-mono text-[10px] text-muted-foreground"
						title={formatTimestamp(instance.updated_at)}
					>
						{savedResources
							? `r${savedResourcesRevision ?? instance.revision ?? 0} · ${formatRelativeTime(instance.updated_at)}`
							: t('detail.resources.defaultNote')}
					</span>
				</div>
			</div>
		{/if}
	</section>

	{#if fleetQuery.isPending}
		<div class="flex flex-col gap-3">
			<Skeleton class="h-16 w-full" />
			<Skeleton class="h-28 w-full" />
			<Skeleton class="h-44 w-full" />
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
						<Button variant="outline" size="sm" class="min-h-11 sm:min-h-0" href="/">
							<ArrowLeftIcon class="size-3" />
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
					<Button variant="outline" size="sm" class="min-h-11 sm:min-h-0" href="/">
						<ArrowLeftIcon class="size-3" />
						<span>{t('common.backToFleet')}</span>
					</Button>
				{/snippet}
			</EmptyState>
		{/if}
	{:else}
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

		{#if instanceDrift}
			<Alert
				title={t('runtime.drift.alertTitle')}
				description={formatVersionDriftReason(instanceDrift)}
			>
				{#snippet icon()}
					<TriangleAlertIcon />
				{/snippet}
				{#if instance.managed === true}
					<p class="mt-1 text-[11px] text-muted-foreground">
						{t('runtime.drift.alertHintManaged')}
					</p>
				{/if}
			</Alert>
		{/if}

		<!-- Dedicated Desktop / Computer-Use Hardware Readout -->
		{#if desktopFormatted}
			{@const isDesktopProfile = instance.profile === 'desktop'}
			{@const ds = instance.desktop_status}
			<Panel
				kicker={t('detail.desktopPanel.kicker')}
				title={t('detail.desktopPanel.title')}
				noPadding
			>
				{#snippet actions()}
					<StatusBadge
						kind="desktop"
						value={instance.desktop_status}
						profile={instance.profile}
					/>
				{/snippet}
				<div
					class="grid grid-cols-1 gap-px bg-border sm:grid-cols-2 lg:grid-cols-4 font-mono text-xs"
				>
					<div class="flex min-w-0 flex-col gap-1 bg-background/60 p-3">
						<span class="bp-kicker">{t('detail.desktopPanel.runtime')}</span>
						<span class="inline-flex items-center gap-1.5 text-[11px] font-medium text-foreground">
							<StatusLed
								tone={ds?.available ? 'cyan' : isDesktopProfile ? 'warn' : 'muted'}
								pulse={Boolean(ds?.available)}
								size="xs"
							/>
							<span>
								{#if ds?.available}
									{t('detail.desktopPanel.available')}
								{:else if isDesktopProfile}
									{t('detail.desktopPanel.unavailable')}
								{:else}
									{t('detail.desktopPanel.headless')}
								{/if}
							</span>
						</span>
					</div>

					<div class="flex min-w-0 flex-col gap-1 bg-background/60 p-3">
						<span class="bp-kicker">{t('detail.desktopPanel.computerUse')}</span>
						<span class="inline-flex items-center gap-1.5 text-[11px] font-medium text-foreground">
							<StatusLed
								tone={ds?.available && ds?.computer_use_ready
									? 'ok'
									: ds?.available || isDesktopProfile
										? 'warn'
										: 'muted'}
								pulse={Boolean(ds?.available && ds?.computer_use_ready)}
								size="xs"
							/>
							<span>
								{#if ds?.available && ds?.computer_use_ready}
									{t('detail.desktopPanel.ready')}
								{:else if ds?.available || isDesktopProfile}
									{t('detail.desktopPanel.notReady')}
								{:else}
									—
								{/if}
							</span>
						</span>
					</div>

					<div class="flex min-w-0 flex-col gap-1 bg-background/60 p-3">
						<span class="bp-kicker">{t('detail.desktopPanel.display')}</span>
						<span class="truncate text-[11px] text-foreground">
							{desktopFormatted.display ?? '—'}
						</span>
					</div>

					<div class="flex min-w-0 flex-col gap-1 bg-background/60 p-3">
						<span class="bp-kicker">{t('detail.desktopPanel.detail')}</span>
						<span class="break-words text-[11px] text-muted-foreground">
							{desktopFormatted.detail ?? desktopFormatted.label}
						</span>
					</div>
				</div>
			</Panel>
		{/if}

		<!-- Action Command Bar -->
		<InstanceActionsBar
			{instance}
			hostNodeOffline={hostNode?.status === 'offline'}
			busy={isTrackedJobActive}
			{savedResources}
			onJobEnqueued={handleJobEnqueued}
			onResourcesUpdated={handleResourcesUpdated}
		/>

		<!-- Job Execution Timeline & Log Telemetry -->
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

		<!-- Technical Specification Tabs -->
		<Tabs.Root bind:value={activeTab} class="min-w-0">
			<Tabs.List>
				<Tabs.Trigger value="overview">{t('detail.tabs.overview')}</Tabs.Trigger>
				<Tabs.Trigger value="platform">{t('detail.tabs.platform')}</Tabs.Trigger>
				<Tabs.Trigger value="ports">
					{t('detail.tabs.ports', { count: formatNumber(instance.ports?.length ?? 0) })}
				</Tabs.Trigger>
			</Tabs.List>

			<Tabs.Content value="overview" class="min-w-0">
				<div class="flex min-w-0 flex-col gap-4">
					<Panel
						kicker="SPEC // RUNTIME"
						title={t('runtime.title')}
						description={t('runtime.desc')}
					>
						{#snippet actions()}
							<StatusBadge kind="profile" value={instance.profile} />
							{#if instanceDrift}
								<StatusBadge kind="drift" title={formatVersionDriftReason(instanceDrift)} />
							{/if}
						{/snippet}
						<MetadataGrid items={runtimeMetadata} />
					</Panel>

					{#if savedResources}
						<Panel
							kicker="SPEC // PENDING LIMITS"
							title={t('runtime.resources.title')}
							description={t('runtime.resources.desc', {
								revision: formatNumber(savedResourcesRevision ?? instance.revision ?? 0)
							})}
						>
							<MetadataGrid items={savedResourcesMetadata} />
						</Panel>
					{/if}

					<Panel
						kicker="SPEC // MODULE"
						title={t('detail.overview.title')}
						description={instance.managed === true
							? t('detail.overview.descManaged')
							: t('detail.overview.descDiscovered')}
					>
						<MetadataGrid items={instanceMetadata} />
					</Panel>
				</div>
			</Tabs.Content>

			<Tabs.Content value="platform" class="min-w-0">
				<div class="flex min-w-0 flex-col gap-4">
					{#if hostNode}
						<Panel
							kicker={hostNodeSlot ? `${t('bus.nodeSlot', { slot: hostNodeSlot })} // HOST` : 'HOST'}
							title={t('detail.node.panelTitle', { name: hostNode.name })}
							description={t('detail.node.panelDesc')}
						>
							{#snippet actions()}
								<StatusBadge kind="node" value={hostNode.status} />
								{#if hostNode.platform?.tier}
									<StatusBadge kind="tier" value={hostNode.platform.tier} />
								{/if}
							{/snippet}
							<MetadataGrid items={nodeMetadata} />
						</Panel>

						{#if hostNode.platform}
							<Panel
								kicker="PLATFORM // ADR-0002"
								title={t('detail.platform.panelTitle')}
								description={t('detail.platform.panelDesc')}
							>
								<div class="flex min-w-0 flex-col gap-3">
									<MetadataGrid items={platformMetadata} />

									<div class="flex flex-col gap-1.5">
										<span class="bp-kicker">
											{t('detail.platform.capabilitiesHeading')}
										</span>
										{#if hostNode.platform.capabilities && hostNode.platform.capabilities.length > 0}
											<div class="flex flex-wrap gap-1.5">
												{#each hostNode.platform.capabilities as cap (cap)}
													<Badge variant="outline" class="bg-background font-mono">{cap}</Badge>
												{/each}
											</div>
										{:else}
											<p class="font-mono text-xs text-muted-foreground">
												{t('detail.platform.noCapabilities')}
											</p>
										{/if}
									</div>

									<div class="flex flex-col gap-1.5">
										<span class="bp-kicker">
											{t('detail.platform.limitationsHeading')}
										</span>
										{#if hostNode.platform.limitations && hostNode.platform.limitations.length > 0}
											<Alert
												title={t('detail.platform.limitationsAlertTitle')}
												description={t('detail.platform.limitationsAlertDesc')}
											>
												{#snippet icon()}
													<TriangleAlertIcon />
												{/snippet}
												<ul class="mt-1.5 list-disc space-y-0.5 pl-4 text-xs">
													{#each hostNode.platform.limitations as limitation (limitation)}
														<li class="break-words">{limitation}</li>
													{/each}
												</ul>
											</Alert>
										{:else}
											<p class="font-mono text-xs text-muted-foreground">
												{t('detail.platform.noLimitations')}
											</p>
										{/if}
									</div>
								</div>
							</Panel>
						{:else}
							<Alert
								title={t('detail.platform.unavailableTitle')}
								description={t('detail.platform.unavailableDesc')}
							/>
						{/if}
					{:else}
						<Alert
							variant="destructive"
							title={t('detail.nodeMissing.title')}
							description={t('detail.nodeMissing.desc', { nodeId: instance.node_id })}
						/>
					{/if}
				</div>
			</Tabs.Content>

			<Tabs.Content value="ports" class="min-w-0">
				<Panel
					kicker="BUS // PORTS"
					title={t('detail.ports.panelTitle')}
					description={t('detail.ports.panelDesc')}
					noPadding
				>
					{#if instance.ports && instance.ports.length > 0}
						<div class="hidden md:block">
							<DataTable data={instance.ports} columns={portColumns} />
						</div>
						<div class="divide-y divide-border md:hidden">
							{#each instance.ports as port, idx (`${port.container_port}-${port.protocol}-${port.host_port ?? ''}-${idx}`)}
								<div class="flex flex-col gap-1.5 p-3 text-xs">
									<div class="flex items-center justify-between gap-2">
										<span class="font-mono font-medium text-foreground">
											{formatPortMapping(port)}
										</span>
										<Badge variant="outline" class="font-mono text-[10px]">
											{port.protocol.toUpperCase()}
										</Badge>
									</div>
									<div class="grid grid-cols-2 gap-x-3 gap-y-1 text-[11px] text-muted-foreground">
										<div class="flex min-w-0 flex-col">
											<span class="bp-kicker">{t('detail.ports.col.containerPort')}</span>
											<span class="font-mono text-foreground">{port.container_port}</span>
										</div>
										<div class="flex min-w-0 flex-col">
											<span class="bp-kicker">{t('detail.ports.col.hostPort')}</span>
											<span class="font-mono text-foreground">
												{port.host_port != null ? port.host_port : '—'}
											</span>
										</div>
										<div class="col-span-2 flex min-w-0 flex-col">
											<span class="bp-kicker">{t('detail.ports.col.hostBindIp')}</span>
											<span class="break-all font-mono text-foreground">
												{port.host_ip ?? '—'}
											</span>
										</div>
									</div>
								</div>
							{/each}
						</div>
					{:else}
						<div class="p-3">
							<EmptyState
								title={t('detail.ports.emptyTitle')}
								description={t('detail.ports.emptyDesc')}
							/>
						</div>
					{/if}
				</Panel>
			</Tabs.Content>
		</Tabs.Root>
	{/if}
</div>
