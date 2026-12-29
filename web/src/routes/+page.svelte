<script lang="ts">
	import { createQuery } from '@tanstack/svelte-query';
	import AlertCircleIcon from '@lucide/svelte/icons/alert-circle';
	import PlusIcon from '@lucide/svelte/icons/plus';
	import RefreshCwIcon from '@lucide/svelte/icons/refresh-cw';
	import { toast } from 'svelte-sonner';
	import { formatApiError } from '$lib/api/client';
	import { getFleetOptions } from '$lib/api/generated/@tanstack/svelte-query.gen';
	import type { CreateInstanceResponse, JobSummary } from '$lib/api/generated/types.gen';
	import Alert from '$lib/components/app/alert.svelte';
	import Badge from '$lib/components/app/badge.svelte';
	import Button from '$lib/components/app/button.svelte';
	import FleetSummary from '$lib/components/app/fleet-summary.svelte';
	import Panel from '$lib/components/app/panel.svelte';
	import Skeleton from '$lib/components/app/skeleton.svelte';
	import Spinner from '$lib/components/app/spinner.svelte';
	import CreateInstanceDialog from '$lib/components/patterns/create-instance-dialog.svelte';
	import InstancesTable from '$lib/components/patterns/instances-table.svelte';
	import JobStatusPanel from '$lib/components/patterns/job-status-panel.svelte';
	import NodesTable from '$lib/components/patterns/nodes-table.svelte';
	import { formatJobKind, formatRelativeTime, formatTimestamp } from '$lib/format';
	import { t } from '$lib/i18n';

	const fleetQuery = createQuery(() => getFleetOptions());
	const formattedError = $derived(fleetQuery.isError ? formatApiError(fleetQuery.error) : null);

	let createDialogOpen = $state(false);
	let activeJob = $state<{ job: JobSummary; instanceName: string } | null>(null);

	function handleInstanceCreated(response: CreateInstanceResponse) {
		activeJob = {
			job: response.job,
			instanceName: response.instance.name
		};
	}

	function handleRowJobStarted(job: JobSummary, instanceName: string) {
		activeJob = { job, instanceName };
	}

	function handleJobTerminal(job: JobSummary) {
		if (job.status === 'succeeded') {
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

<div class="flex flex-col gap-4">
	<div class="flex flex-wrap items-center justify-between gap-2 border-b border-border pb-3">
		<div class="flex flex-col gap-0.5">
			<div class="flex flex-wrap items-center gap-2">
				<h1 class="text-sm font-semibold tracking-tight text-foreground">{t('fleet.title')}</h1>
				<Badge variant="outline" class="h-5 text-[10px] text-muted-foreground">
					{t('app.phaseBadge')}
				</Badge>
			</div>
			<p class="text-[11px] text-muted-foreground tabular-nums">
				{#if fleetQuery.data}
					{t('fleet.snapshotAt', {
						relative: formatRelativeTime(fleetQuery.data.generated_at),
						timestamp: formatTimestamp(fleetQuery.data.generated_at)
					})}
				{:else if fleetQuery.isPending}
					{t('fleet.loadingSnapshot')}
				{:else}
					{t('fleet.subtitleFallback')}
				{/if}
			</p>
		</div>

		<div class="flex items-center gap-2">
			<Button
				variant="default"
				size="sm"
				disabled={!fleetQuery.data || fleetQuery.data.nodes.length === 0}
				onclick={() => (createDialogOpen = true)}
			>
				<PlusIcon class="size-3" />
				<span>{t('actions.createInstance')}</span>
			</Button>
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
				<span>{t('common.refresh')}</span>
			</Button>
		</div>
	</div>

	{#if activeJob}
		<JobStatusPanel
			jobId={activeJob.job.id}
			initialJob={activeJob.job}
			instanceName={activeJob.instanceName}
			showInstanceLink={true}
			notifyOnTerminal={true}
			onTerminal={handleJobTerminal}
			onDismiss={() => (activeJob = null)}
		/>
	{/if}

	{#if fleetQuery.isPending}
		<FleetSummary loading />

		<Panel title={t('fleet.loadingInstancesTitle')} description={t('fleet.loadingInstancesDesc')}>
			<div class="flex flex-col gap-2">
				<Skeleton class="h-7 w-full" />
				<Skeleton class="h-8 w-full" />
				<Skeleton class="h-8 w-full" />
				<Skeleton class="h-8 w-full" />
			</div>
		</Panel>

		<Panel title={t('fleet.loadingNodesTitle')} description={t('fleet.loadingNodesDesc')}>
			<div class="flex flex-col gap-2">
				<Skeleton class="h-7 w-full" />
				<Skeleton class="h-8 w-full" />
				<Skeleton class="h-8 w-full" />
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
				<p class="mt-1 font-mono text-[11px]">{formattedError.details}</p>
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
		/>

		<InstancesTable
			instances={fleetQuery.data.instances}
			nodes={fleetQuery.data.nodes}
			onJobStarted={handleRowJobStarted}
		/>

		<NodesTable nodes={fleetQuery.data.nodes} />
	{/if}
</div>

<CreateInstanceDialog
	bind:open={createDialogOpen}
	nodes={fleetQuery.data?.nodes ?? []}
	onCreated={handleInstanceCreated}
/>
