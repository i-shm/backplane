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
		InstanceAction,
		JobSummary,
		PortMapping
	} from '$lib/api/generated/types.gen';
	import Alert from '$lib/components/app/alert.svelte';
	import Badge from '$lib/components/app/badge.svelte';
	import Button from '$lib/components/app/button.svelte';
	import DataTable, {
		type BackplaneTableFeatures
	} from '$lib/components/app/data-table.svelte';
	import EmptyState from '$lib/components/app/empty-state.svelte';
	import MetadataGrid, { type MetadataItem } from '$lib/components/app/metadata-grid.svelte';
	import Panel from '$lib/components/app/panel.svelte';
	import Skeleton from '$lib/components/app/skeleton.svelte';
	import Spinner from '$lib/components/app/spinner.svelte';
	import StatusBadge from '$lib/components/app/status-badge.svelte';
	import * as Tabs from '$lib/components/app/tabs/index.js';
	import InstanceActionsBar from '$lib/components/patterns/instance-actions-bar.svelte';
	import JobStatusPanel from '$lib/components/patterns/job-status-panel.svelte';
	import {
		formatBytes,
		formatJobKind,
		formatOsFamily,
		formatPortMapping,
		formatRelativeTime,
		formatRuntimeKind,
		formatSupportTier,
		formatTimestamp
	} from '$lib/format';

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

	const hostNode = $derived(
		instance
			? (fleetQuery.data?.nodes.find((node) => node.id === instance.node_id) ?? null)
			: null
	);

	let activeTab = $state('overview');
	let trackedJob = $state<JobSummary | null>(null);
	let trackedForInstanceId = $state<string | null>(null);
	let deletedInstanceName = $state<string | null>(null);

	$effect(() => {
		if (trackedForInstanceId !== instanceId) {
			trackedForInstanceId = instanceId;
			trackedJob = null;
			deletedInstanceName = null;
		}
	});

	const effectiveJobId = $derived(
		trackedJob?.id ?? (instance?.managed === true ? (instance.last_job_id ?? null) : null)
	);

	const isTrackedJobActive = $derived(
		trackedJob !== null && !isTerminalJobStatus(trackedJob.status)
	);

	function handleJobEnqueued(action: InstanceAction, job: JobSummary) {
		trackedJob = job;
		if (action === 'delete') {
			deletedInstanceName = instance?.name ?? instanceId;
		}
	}

	function handleJobChange(job: JobSummary) {
		if (trackedJob && trackedJob.id === job.id) {
			trackedJob = job;
		}
	}

	function handleJobTerminal(job: JobSummary) {
		if (trackedJob && trackedJob.id === job.id) {
			trackedJob = job;
		}
		if (job.status === 'succeeded') {
			if (job.kind === 'delete_instance') {
				const targetName = instance?.name ?? instanceId;
				deletedInstanceName = targetName;
				toast.success(`Deleted instance "${targetName}"`, {
					description: `Job ${job.id} completed`
				});
				void goto('/');
				return;
			}
			toast.success(`${formatJobKind(job.kind)} succeeded`, {
				description: `Job ${job.id} completed`
			});
		} else if (job.status === 'failed') {
			toast.error(`${formatJobKind(job.kind)} failed`, {
				description: job.error ?? `Job ${job.id} failed on node agent.`
			});
		}
	}

	const portColumnHelper = createColumnHelper<BackplaneTableFeatures, PortMapping>();
	const portColumns = [
		portColumnHelper.accessor('container_port', {
			header: 'Container Port',
			cell: (info) => renderSnippet(monoCell, { value: String(info.getValue()) })
		}),
		portColumnHelper.accessor((row) => row.host_ip ?? '—', {
			id: 'host_ip',
			header: 'Host Bind IP',
			cell: (info) => renderSnippet(monoCell, { value: info.getValue() })
		}),
		portColumnHelper.accessor((row) => (row.host_port != null ? String(row.host_port) : '—'), {
			id: 'host_port',
			header: 'Host Port',
			cell: (info) => renderSnippet(monoCell, { value: info.getValue() })
		}),
		portColumnHelper.accessor('protocol', {
			header: 'Protocol',
			cell: (info) => renderSnippet(monoCell, { value: info.getValue().toUpperCase() })
		}),
		portColumnHelper.display({
			id: 'mapping',
			header: 'Mapping',
			cell: (info) => renderSnippet(monoCell, { value: formatPortMapping(info.row.original) })
		})
	];

	const instanceMetadata = $derived.by((): MetadataItem[] => {
		if (!instance) return [];
		return [
			{ label: 'Instance ID', value: instance.id, mono: true },
			{ label: 'Container Name', value: instance.name, mono: true },
			{
				label: 'Management',
				value: instance.managed === true ? 'Managed by Backplane' : 'Unmanaged (read-only)'
			},
			{
				label: 'Desired State',
				value: instance.desired_state ?? '—',
				mono: Boolean(instance.desired_state)
			},
			{
				label: 'Spec Revision',
				value: instance.managed === true ? `r${instance.revision ?? 0}` : '0 (unmanaged)',
				mono: true
			},
			{
				label: 'Last Job ID',
				value: instance.last_job_id ?? '—',
				mono: Boolean(instance.last_job_id)
			},
			{ label: 'Container Image', value: instance.image, mono: true },
			{ label: 'Host Node ID', value: instance.node_id, mono: true },
			{
				label: 'External URL',
				value: instance.url ?? '—',
				href: instance.url ?? null,
				mono: Boolean(instance.url)
			},
			{ label: 'Runtime Status Text', value: instance.status_text ?? '—' },
			{
				label: 'Last Updated',
				value: `${formatTimestamp(instance.updated_at)} (${formatRelativeTime(instance.updated_at)})`
			},
			{
				label: 'Published Ports',
				value:
					instance.ports && instance.ports.length > 0
						? instance.ports.map(formatPortMapping).join(', ')
						: 'None reported',
				mono: Boolean(instance.ports && instance.ports.length > 0)
			}
		];
	});

	const nodeMetadata = $derived.by((): MetadataItem[] => {
		if (!hostNode) return [];
		const platform = hostNode.platform;
		return [
			{ label: 'Node Name', value: hostNode.name },
			{ label: 'Node ID', value: hostNode.id, mono: true },
			{ label: 'Agent Version', value: hostNode.agent_version, mono: true },
			{
				label: 'Podman / Runtime Version',
				value: platform?.runtime_version ?? hostNode.podman_version ?? '—',
				mono: true
			},
			{ label: 'CPU Threads', value: `${hostNode.cpu_count} vCPU` },
			{ label: 'Total Memory', value: formatBytes(hostNode.memory_total_bytes) },
			{ label: 'Disk Available', value: formatBytes(hostNode.disk_available_bytes) },
			{
				label: 'Last Heartbeat',
				value: `${formatTimestamp(hostNode.last_seen_at)} (${formatRelativeTime(hostNode.last_seen_at)})`
			}
		];
	});

	const platformMetadata = $derived.by((): MetadataItem[] => {
		const platform = hostNode?.platform;
		if (!platform) return [];
		return [
			{ label: 'Operating System', value: formatOsFamily(platform.os) },
			{ label: 'Architecture', value: platform.arch, mono: true },
			{ label: 'Support Tier', value: formatSupportTier(platform.tier) },
			{ label: 'Active Runtime Kind', value: formatRuntimeKind(platform.runtime_kind) },
			{
				label: 'Supported Runtime Kinds',
				value:
					platform.runtime_kinds && platform.runtime_kinds.length > 0
						? platform.runtime_kinds.map((k) => formatRuntimeKind(k)).join(', ')
						: '—'
			},
			{ label: 'Service Manager', value: platform.service_manager, mono: true },
			{ label: 'Ingress Connector', value: platform.ingress_kind, mono: true },
			{
				label: 'Bot Screen Support',
				value:
					platform.supports_bot_screen === undefined
						? '—'
						: platform.supports_bot_screen
							? 'Supported (in-container)'
							: 'Not reported'
			}
		];
	});
</script>

{#snippet monoCell({ value }: { value: string })}
	<span class="font-mono text-[11px]">{value}</span>
{/snippet}

<svelte:head>
	<title>{instance ? `${instance.name} — Backplane` : 'Instance Detail — Backplane'}</title>
</svelte:head>

<div class="flex flex-col gap-4">
	<div class="flex flex-wrap items-center justify-between gap-2 border-b border-border pb-3">
		<div class="flex items-center gap-2">
			<Button variant="outline" size="sm" href="/">
				<ArrowLeftIcon class="size-3" />
				<span>Fleet</span>
			</Button>
			{#if instance}
				<div class="flex flex-wrap items-center gap-2">
					<h1 class="text-sm font-semibold tracking-tight text-foreground">{instance.name}</h1>
					<StatusBadge kind="managed" value={Boolean(instance.managed)} />
					<StatusBadge kind="instance" value={instance.state} />
					<StatusBadge kind="health" value={instance.health} />
				</div>
			{:else}
				<h1 class="text-sm font-semibold tracking-tight text-foreground">Instance Detail</h1>
			{/if}
		</div>

		<div class="flex items-center gap-2">
			{#if instance?.url}
				<Button
					variant="outline"
					size="sm"
					href={instance.url}
					target="_blank"
					rel="noopener noreferrer"
				>
					<span>Open URL</span>
					<ExternalLinkIcon class="size-3" />
				</Button>
			{/if}
			<Button
				variant="outline"
				size="sm"
				disabled={fleetQuery.isFetching}
				onclick={() => fleetQuery.refetch()}
			>
				{#if fleetQuery.isFetching}
					<Spinner class="size-3" />
				{:else}
					<RefreshCwIcon class="size-3" />
				{/if}
				<span>Refresh</span>
			</Button>
		</div>
	</div>

	{#if fleetQuery.isPending}
		<div class="flex flex-col gap-3">
			<Skeleton class="h-8 w-64" />
			<Skeleton class="h-36 w-full" />
			<Skeleton class="h-36 w-full" />
		</div>
	{:else if fleetQuery.isError && formattedError}
		<Alert
			variant="destructive"
			title={formattedError.code
				? `Failed to load fleet (${formattedError.code})`
				: 'Failed to load fleet'}
			description={formattedError.message}
		>
			{#snippet icon()}
				<AlertCircleIcon />
			{/snippet}
			{#if formattedError.details}
				<p class="mt-1 font-mono text-[11px]">{formattedError.details}</p>
			{/if}
			{#snippet action()}
				<Button variant="outline" size="sm" onclick={() => fleetQuery.refetch()}>
					Retry
				</Button>
			{/snippet}
		</Alert>
	{:else if !instance}
		{#if deletedInstanceName || trackedJob?.kind === 'delete_instance'}
			<div class="flex flex-col gap-4">
				{#if trackedJob && !isTerminalJobStatus(trackedJob.status)}
					<JobStatusPanel
						jobId={trackedJob.id}
						initialJob={trackedJob}
						title="Active Lifecycle Job"
						notifyOnTerminal={true}
						onJobChange={handleJobChange}
						onTerminal={handleJobTerminal}
					/>
				{/if}
				<EmptyState
					title="Instance deleted"
					description={`Managed instance "${deletedInstanceName ?? instanceId}" has been removed from the fleet.`}
				>
					{#snippet icon()}
						<CircleCheckIcon />
					{/snippet}
					{#snippet actions()}
						<Button variant="outline" size="sm" href="/">
							<ArrowLeftIcon class="size-3" />
							<span>Back to Fleet</span>
						</Button>
					{/snippet}
				</EmptyState>
			</div>
		{:else}
			<EmptyState
				title="Instance not found"
				description={`No instance with ID "${instanceId}" is present in the current fleet snapshot.`}
			>
				{#snippet icon()}
					<SearchXIcon />
				{/snippet}
				{#snippet actions()}
					<Button variant="outline" size="sm" href="/">
						<ArrowLeftIcon class="size-3" />
						<span>Back to Fleet</span>
					</Button>
				{/snippet}
			</EmptyState>
		{/if}
	{:else}
		{#if hostNode?.status === 'offline'}
			<Alert
				variant="destructive"
				title="Hosting node is offline"
				description={`Node "${hostNode.name}" has not sent a heartbeat within the liveness window (last seen ${formatTimestamp(hostNode.last_seen_at)}). Reported instance health is treated as stale/unknown until heartbeats resume.`}
			>
				{#snippet icon()}
					<TriangleAlertIcon />
				{/snippet}
			</Alert>
		{/if}

		<InstanceActionsBar
			{instance}
			hostNodeOffline={hostNode?.status === 'offline'}
			busy={isTrackedJobActive}
			onJobEnqueued={handleJobEnqueued}
		/>

		{#if effectiveJobId}
			<JobStatusPanel
				jobId={effectiveJobId}
				initialJob={trackedJob}
				title={trackedJob ? 'Active Lifecycle Job' : 'Latest Lifecycle Job'}
				notifyOnTerminal={trackedJob !== null && trackedJob.id === effectiveJobId}
				onJobChange={handleJobChange}
				onTerminal={handleJobTerminal}
			/>
		{/if}

		<Tabs.Root bind:value={activeTab}>
			<Tabs.List>
				<Tabs.Trigger value="overview">Overview</Tabs.Trigger>
				<Tabs.Trigger value="platform">Host & Platform</Tabs.Trigger>
				<Tabs.Trigger value="ports">
					Network & Ports ({instance.ports?.length ?? 0})
				</Tabs.Trigger>
			</Tabs.List>

			<Tabs.Content value="overview">
				<Panel
					title="Instance Metadata"
					description={instance.managed === true
						? 'Backplane-managed container specification and latest heartbeat status.'
						: 'Read-only container state derived from the hosting node agent heartbeat.'}
				>
					<MetadataGrid items={instanceMetadata} />
				</Panel>
			</Tabs.Content>

			<Tabs.Content value="platform">
				<div class="flex flex-col gap-4">
					{#if hostNode}
						<Panel
							title={`Hosting Node: ${hostNode.name}`}
							description="Machine capacity and agent metadata reported by the host."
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
								title="Platform Capabilities & Limitations"
								description="Reported by backplane-platform adapter (ADR 0002)."
							>
								<div class="flex flex-col gap-3">
									<MetadataGrid items={platformMetadata} />

									<div class="flex flex-col gap-1.5">
										<span class="text-[11px] font-medium text-muted-foreground">
											Reported Capabilities
										</span>
										{#if hostNode.platform.capabilities && hostNode.platform.capabilities.length > 0}
											<div class="flex flex-wrap gap-1.5">
												{#each hostNode.platform.capabilities as cap (cap)}
													<Badge variant="outline" class="font-mono">{cap}</Badge>
												{/each}
											</div>
										{:else}
											<p class="text-xs text-muted-foreground">No capability tags reported.</p>
										{/if}
									</div>

									<div class="flex flex-col gap-1.5">
										<span class="text-[11px] font-medium text-muted-foreground">
											Platform Limitations & Prerequisites
										</span>
										{#if hostNode.platform.limitations && hostNode.platform.limitations.length > 0}
											<Alert
												title="Explicit host limitations"
												description="Control-plane scheduling fails closed against these host constraints."
											>
												{#snippet icon()}
													<TriangleAlertIcon />
												{/snippet}
												<ul class="mt-1.5 list-disc space-y-0.5 pl-4 text-xs">
													{#each hostNode.platform.limitations as limitation (limitation)}
														<li>{limitation}</li>
													{/each}
												</ul>
											</Alert>
										{:else}
											<p class="text-xs text-muted-foreground">
												No explicit limitations reported by this host adapter.
											</p>
										{/if}
									</div>
								</div>
							</Panel>
						{:else}
							<Alert
								title="Platform capability block unavailable"
								description="This node has not reported a PlatformCapabilities block yet."
							/>
						{/if}
					{:else}
						<Alert
							variant="destructive"
							title="Host node record not found"
							description={`Node "${instance.node_id}" was not returned in the current fleet snapshot.`}
						/>
					{/if}
				</div>
			</Tabs.Content>

			<Tabs.Content value="ports">
				<Panel
					title="Published Ports & Ingress"
					description="Container port mappings reported by Podman REST inspection. Control plane does not proxy user chat traffic."
					noPadding
				>
					{#if instance.ports && instance.ports.length > 0}
						<DataTable data={instance.ports} columns={portColumns} />
					{:else}
						<div class="p-3">
							<EmptyState
								title="No published ports reported"
								description="This instance did not report any published host/container port bindings in the latest heartbeat."
							/>
						</div>
					{/if}
				</Panel>
			</Tabs.Content>
		</Tabs.Root>
	{/if}
</div>
