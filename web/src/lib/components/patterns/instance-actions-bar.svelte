<script lang="ts">
	import { createMutation, useQueryClient } from '@tanstack/svelte-query';
	import AlertCircleIcon from '@lucide/svelte/icons/alert-circle';
	import LockIcon from '@lucide/svelte/icons/lock';
	import PlayIcon from '@lucide/svelte/icons/play';
	import RotateCwIcon from '@lucide/svelte/icons/rotate-cw';
	import SquareIcon from '@lucide/svelte/icons/square';
	import TrashIcon from '@lucide/svelte/icons/trash';
	import { toast } from 'svelte-sonner';
	import {
		createIdempotencyKey,
		formatApiError,
		type FormattedApiError
	} from '$lib/api/client';
	import {
		getFleetQueryKey,
		postInstanceActionMutation
	} from '$lib/api/generated/@tanstack/svelte-query.gen';
	import type {
		InstanceAction,
		InstanceSummary,
		JobSummary
	} from '$lib/api/generated/types.gen';
	import Alert from '$lib/components/app/alert.svelte';
	import Button from '$lib/components/app/button.svelte';
	import Panel from '$lib/components/app/panel.svelte';
	import Spinner from '$lib/components/app/spinner.svelte';
	import StatusBadge from '$lib/components/app/status-badge.svelte';
	import DeleteInstanceDialog from '$lib/components/patterns/delete-instance-dialog.svelte';
	import { formatInstanceAction } from '$lib/format';

	let {
		instance,
		hostNodeOffline = false,
		busy = false,
		onJobEnqueued
	}: {
		instance: InstanceSummary;
		hostNodeOffline?: boolean;
		busy?: boolean;
		onJobEnqueued?: (action: InstanceAction, job: JobSummary) => void;
	} = $props();

	const queryClient = useQueryClient();

	let deleteDialogOpen = $state(false);
	let pendingAction = $state<InstanceAction | null>(null);
	let actionError = $state<FormattedApiError | null>(null);

	const actionMutation = createMutation(() => ({
		...postInstanceActionMutation()
	}));

	const isBusy = $derived(
		actionMutation.isPending || busy || instance.state === 'deleting'
	);

	async function runAction(action: InstanceAction) {
		if (!instance.managed || isBusy) return;
		pendingAction = action;
		actionError = null;
		try {
			const response = await actionMutation.mutateAsync({
				path: { id: instance.id },
				body: { action },
				headers: {
					'Idempotency-Key': createIdempotencyKey(`web-${action}`)
				}
			});
			toast.success(`${formatInstanceAction(action)} queued for ${instance.name}`, {
				description: `Job ${response.job.id} (${response.job.status})`
			});
			void queryClient.invalidateQueries({ queryKey: getFleetQueryKey() });
			onJobEnqueued?.(action, response.job);
		} catch (error) {
			const formatted = formatApiError(error);
			actionError = formatted;
			toast.error(
				formatted.code
					? `${formatInstanceAction(action)} failed (${formatted.code})`
					: `${formatInstanceAction(action)} failed`,
				{
					description: formatted.message
				}
			);
		} finally {
			pendingAction = null;
		}
	}
</script>

{#if instance.managed === true}
	<Panel
		title="Lifecycle Actions"
		description={hostNodeOffline
			? 'Hosting node is offline; queued actions execute once agent heartbeats resume.'
			: 'Actions enqueue durable jobs pulled by the hosting node agent.'}
	>
		{#snippet actions()}
			<div class="flex flex-wrap items-center gap-1.5">
				<StatusBadge kind="managed" value={true} />
				{#if instance.desired_state}
					<span class="font-mono text-[11px] text-muted-foreground">
						desired: {instance.desired_state}
					</span>
				{/if}
				{#if instance.revision != null && instance.revision > 0}
					<span class="font-mono text-[11px] text-muted-foreground tabular-nums">
						r{instance.revision}
					</span>
				{/if}
			</div>
		{/snippet}

		<div class="flex flex-col gap-3">
			<div class="flex flex-wrap items-center gap-2">
				<Button
					variant="outline"
					size="sm"
					disabled={isBusy || instance.state === 'running'}
					onclick={() => void runAction('start')}
				>
					{#if pendingAction === 'start'}
						<Spinner class="size-3" />
					{:else}
						<PlayIcon class="size-3" />
					{/if}
					<span>Start</span>
				</Button>

				<Button
					variant="outline"
					size="sm"
					disabled={isBusy || instance.state === 'stopped'}
					onclick={() => void runAction('stop')}
				>
					{#if pendingAction === 'stop'}
						<Spinner class="size-3" />
					{:else}
						<SquareIcon class="size-3" />
					{/if}
					<span>Stop</span>
				</Button>

				<Button
					variant="outline"
					size="sm"
					disabled={isBusy}
					onclick={() => void runAction('restart')}
				>
					{#if pendingAction === 'restart'}
						<Spinner class="size-3" />
					{:else}
						<RotateCwIcon class="size-3" />
					{/if}
					<span>Restart</span>
				</Button>

				<Button
					variant="destructive"
					size="sm"
					disabled={isBusy}
					onclick={() => (deleteDialogOpen = true)}
				>
					{#if pendingAction === 'delete'}
						<Spinner class="size-3" />
					{:else}
						<TrashIcon class="size-3" />
					{/if}
					<span>Delete</span>
				</Button>

				{#if busy && !actionMutation.isPending}
					<span class="inline-flex items-center gap-1.5 text-[11px] text-muted-foreground">
						<Spinner class="size-3" />
						<span>Job in progress...</span>
					</span>
				{/if}
			</div>

			{#if actionError}
				<Alert
					variant="destructive"
					title={actionError.code
						? `Action rejected (${actionError.code})`
						: 'Action failed'}
					description={actionError.message}
				>
					{#snippet icon()}
						<AlertCircleIcon />
					{/snippet}
					{#if actionError.details}
						<p class="mt-1 font-mono text-[11px]">{actionError.details}</p>
					{/if}
					{#snippet action()}
						<Button variant="outline" size="xs" onclick={() => (actionError = null)}>
							Dismiss
						</Button>
					{/snippet}
				</Alert>
			{/if}
		</div>
	</Panel>

	<DeleteInstanceDialog
		bind:open={deleteDialogOpen}
		{instance}
		pending={isBusy}
		onConfirm={() => void runAction('delete')}
	/>
{:else}
	<Alert
		title="Unmanaged container (read-only)"
		description="Backplane only mutates containers carrying backplane.managed=true and backplane.instance-id. Lifecycle actions are disabled for externally discovered containers."
	>
		{#snippet icon()}
			<LockIcon />
		{/snippet}
	</Alert>
{/if}
