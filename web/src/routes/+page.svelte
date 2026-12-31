<script lang="ts">
	import { createQuery } from '@tanstack/svelte-query';
	import AlertCircleIcon from '@lucide/svelte/icons/alert-circle';
	import RefreshCwIcon from '@lucide/svelte/icons/refresh-cw';
	import { toast } from 'svelte-sonner';
	import { formatApiError, isTerminalJobStatus } from '$lib/api/client';
	import { getFleetOptions } from '$lib/api/generated/@tanstack/svelte-query.gen';
	import type { JobSummary } from '$lib/api/generated/types.gen';
	import Alert from '$lib/components/app/alert.svelte';
	import Button from '$lib/components/app/button.svelte';
	import Skeleton from '$lib/components/app/skeleton.svelte';
	import Spinner from '$lib/components/app/spinner.svelte';
	import InstancesTable from '$lib/components/patterns/instances-table.svelte';
	import JobStatusPanel from '$lib/components/patterns/job-status-panel.svelte';
	import NodesTable from '$lib/components/patterns/nodes-table.svelte';
	import { formatJobKind, formatNumber } from '$lib/format';
	import { t } from '$lib/i18n';
	import { fleetActiveJob } from '$lib/state/active-job.svelte';

	const fleetQuery = createQuery(() => ({
		...getFleetOptions(),
		refetchInterval: 30_000
	}));
	const formattedError = $derived(fleetQuery.isError ? formatApiError(fleetQuery.error) : null);

	const activeJob = $derived(fleetActiveJob.current);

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

<div class="flex min-w-0 flex-col gap-6">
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

	<div class="flex flex-wrap items-start justify-between gap-3">
		<div class="flex min-w-0 flex-col gap-1">
			<h1 class="text-2xl font-semibold tracking-tight text-foreground">
				{t('fleet.heading')}
			</h1>
			{#if fleetQuery.data}
				<p class="text-xs text-muted-foreground tabular-nums">
					{t('fleet.summaryLine', {
						online: formatNumber(fleetQuery.data.summary.online_nodes),
						totalNodes: formatNumber(fleetQuery.data.summary.total_nodes),
						running: formatNumber(fleetQuery.data.summary.running_instances),
						totalInstances: formatNumber(fleetQuery.data.summary.total_instances)
					})}
				</p>
			{:else if fleetQuery.isPending}
				<Skeleton class="h-4 w-56" />
			{/if}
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

	{#if fleetQuery.isPending}
		<section class="flex flex-col gap-2.5">
			<Skeleton class="h-4 w-20" />
			<div class="grid gap-3 sm:grid-cols-2">
				<Skeleton class="h-36 w-full" />
				<Skeleton class="h-36 w-full" />
			</div>
		</section>

		<section class="flex flex-col gap-2.5">
			<Skeleton class="h-4 w-24" />
			<div class="flex flex-col gap-2 border border-border bg-card p-3">
				<Skeleton class="h-7 w-full" />
				<Skeleton class="h-8 w-full" />
				<Skeleton class="h-8 w-full" />
			</div>
		</section>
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
		<NodesTable nodes={fleetQuery.data.nodes} />
		<InstancesTable
			instances={fleetQuery.data.instances}
			nodes={fleetQuery.data.nodes}
		/>
	{/if}
</div>
