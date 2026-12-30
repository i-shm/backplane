<script lang="ts">
	import { createQuery } from '@tanstack/svelte-query';
	import AlertCircleIcon from '@lucide/svelte/icons/alert-circle';
	import RefreshCwIcon from '@lucide/svelte/icons/refresh-cw';
	import TriangleAlertIcon from '@lucide/svelte/icons/triangle-alert';
	import { toast } from 'svelte-sonner';
	import { formatApiError, isTerminalJobStatus } from '$lib/api/client';
	import { getFleetOptions } from '$lib/api/generated/@tanstack/svelte-query.gen';
	import type { InstanceSummary, JobSummary } from '$lib/api/generated/types.gen';
	import Alert from '$lib/components/app/alert.svelte';
	import Button from '$lib/components/app/button.svelte';
	import FleetSummary from '$lib/components/app/fleet-summary.svelte';
	import Panel from '$lib/components/app/panel.svelte';
	import Skeleton from '$lib/components/app/skeleton.svelte';
	import Spinner from '$lib/components/app/spinner.svelte';
	import InstancesTable from '$lib/components/patterns/instances-table.svelte';
	import JobStatusPanel from '$lib/components/patterns/job-status-panel.svelte';
	import NodesTable from '$lib/components/patterns/nodes-table.svelte';
	import { formatJobKind, formatNumber, summarizeFleetVersionDrift } from '$lib/format';
	import { t } from '$lib/i18n';
	import { fleetActiveJob } from '$lib/state/active-job.svelte';
	import { fleetUi } from '$lib/state/fleet-ui.svelte';

	const fleetQuery = createQuery(() => getFleetOptions());
	const formattedError = $derived(fleetQuery.isError ? formatApiError(fleetQuery.error) : null);
	const fleetDrift = $derived(
		fleetQuery.data ? summarizeFleetVersionDrift(fleetQuery.data.instances) : null
	);

	const activeJob = $derived(fleetActiveJob.current);
	let linkedInstance = $state<InstanceSummary | null>(null);

	function handleRowJobStarted(job: JobSummary, instanceName: string) {
		fleetActiveJob.set({ job, instanceName });
	}

	function handleJobChange(job: JobSummary) {
		fleetActiveJob.updateJob(job);
	}

	function handleJobTerminal(job: JobSummary) {
		fleetActiveJob.updateJob(job);
		if (job.status === 'succeeded') {
			if (job.kind === 'delete_instance' && activeJob?.instanceName) {
				toast.success(t('toast.instanceDeleted', { name: activeJob.instanceName }), {
					description: t('toast.jobCompleted', { id: job.id })
				});
				return;
			}
			if (job.kind === 'archive_instance' && activeJob?.instanceName) {
				toast.success(t('toast.instanceArchived', { name: activeJob.instanceName }), {
					description: t('toast.jobCompleted', { id: job.id })
				});
				return;
			}
			toast.success(t('toast.jobSucceeded', { kind: formatJobKind(job.kind) }), {
				description: activeJob?.instanceName
					? `${activeJob.instanceName} (${job.id})`
					: t('toast.jobCompleted', { id: job.id })
			});
		} else if (job.status === 'failed') {
			toast.error(t('toast.jobFailed', { kind: formatJobKind(job.kind) }), {
				description: job.error ?? t('toast.jobFailedFallback', { id: job.id })
			});
		}
	}
</script>

<svelte:head>
	<title>{t('title.fleet')}</title>
</svelte:head>

<div class="flex min-w-0 flex-col gap-4">
	{#if activeJob}
		<JobStatusPanel
			jobId={activeJob.job.id}
			initialJob={activeJob.job}
			instanceName={activeJob.instanceName}
			showInstanceLink={true}
			notifyOnTerminal={!isTerminalJobStatus(activeJob.job.status)}
			onJobChange={handleJobChange}
			onTerminal={handleJobTerminal}
			onDismiss={() => fleetActiveJob.clear()}
		/>
	{/if}

	{#if fleetQuery.isPending}
		<FleetSummary loading />

		<Panel
			kicker={t('bus.nodeRailKicker')}
			title={t('fleet.loadingNodesTitle')}
			description={t('fleet.loadingNodesDesc')}
		>
			<div class="grid grid-cols-1 gap-2 md:grid-cols-3">
				<Skeleton class="h-24 w-full" />
				<Skeleton class="h-24 w-full" />
				<Skeleton class="h-24 w-full" />
			</div>
		</Panel>

		<Panel
			kicker={t('bus.instanceBusKicker')}
			title={t('fleet.loadingInstancesTitle')}
			description={t('fleet.loadingInstancesDesc')}
		>
			<div class="flex flex-col gap-2">
				<Skeleton class="h-8 w-full" />
				<Skeleton class="h-10 w-full" />
				<Skeleton class="h-10 w-full" />
				<Skeleton class="h-10 w-full" />
			</div>
		</Panel>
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
	{:else if fleetQuery.data}
		<FleetSummary
			summary={fleetQuery.data.summary}
			instances={fleetQuery.data.instances}
			driftedCount={fleetDrift?.driftedCount ?? 0}
			generatedAt={fleetQuery.data.generated_at}
		>
			{#snippet actions()}
				<Button
					variant="outline"
					size="xs"
					class="min-h-8 font-mono text-[10px] uppercase tracking-[0.05em] sm:min-h-0 sm:h-6"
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
			{/snippet}
		</FleetSummary>

		{#if fleetDrift && fleetDrift.driftedCount > 0}
			<Alert
				title={t('runtime.drift.fleetAlertTitle', {
					count: formatNumber(fleetDrift.driftedCount)
				})}
				description={fleetDrift.latestVersion
					? t('runtime.drift.fleetAlertDesc', {
							count: formatNumber(fleetDrift.driftedCount),
							latest: fleetDrift.latestVersion
						})
					: t('runtime.drift.fleetAlertDescMixed', {
							count: formatNumber(fleetDrift.driftedCount)
						})}
			>
				{#snippet icon()}
					<TriangleAlertIcon />
				{/snippet}
			</Alert>
		{/if}

		<!-- Node Bus Rails -->
		<NodesTable
			nodes={fleetQuery.data.nodes}
			instances={fleetQuery.data.instances}
			selectedNodeId={fleetUi.selectedNodeId}
			linkedNodeId={linkedInstance?.node_id ?? null}
			linkedInstanceName={linkedInstance?.name ?? null}
			onSelectNode={(nodeId) => fleetUi.toggleNodeSelection(nodeId)}
		/>

		<!-- Docked Instance Bus -->
		<InstancesTable
			instances={fleetQuery.data.instances}
			nodes={fleetQuery.data.nodes}
			onJobStarted={handleRowJobStarted}
			onActiveInstanceChange={(inst) => (linkedInstance = inst)}
		/>
	{/if}
</div>
