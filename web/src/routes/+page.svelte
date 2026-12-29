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
			toast.success(`${formatJobKind(job.kind)} succeeded`, {
				description: activeJob?.instanceName
					? `${activeJob.instanceName} (${job.id})`
					: `Job ${job.id}`
			});
		} else if (job.status === 'failed') {
			toast.error(`${formatJobKind(job.kind)} failed`, {
				description: job.error ?? `Job ${job.id} failed on node agent.`
			});
		}
	}
</script>

<svelte:head>
	<title>Fleet — Backplane</title>
</svelte:head>

<div class="flex flex-col gap-4">
	<div class="flex flex-wrap items-center justify-between gap-2 border-b border-border pb-3">
		<div class="flex flex-col gap-0.5">
			<h1 class="text-sm font-semibold tracking-tight text-foreground">Fleet Overview</h1>
			<p class="text-[11px] text-muted-foreground tabular-nums">
				{#if fleetQuery.data}
					Snapshot {formatRelativeTime(fleetQuery.data.generated_at)} ({formatTimestamp(
						fleetQuery.data.generated_at
					)})
				{:else if fleetQuery.isPending}
					Loading control-plane snapshot...
				{:else}
					Fleet inventory from GET /api/v1/fleet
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
				<span>Create Instance</span>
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
				<span>Refresh</span>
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

		<Panel title="Instances" description="Loading instance inventory...">
			<div class="flex flex-col gap-2">
				<Skeleton class="h-7 w-full" />
				<Skeleton class="h-8 w-full" />
				<Skeleton class="h-8 w-full" />
				<Skeleton class="h-8 w-full" />
			</div>
		</Panel>

		<Panel title="Nodes" description="Loading node inventory...">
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
	{:else if fleetQuery.data}
		<FleetSummary summary={fleetQuery.data.summary} />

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
