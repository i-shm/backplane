<!-- Signal Backplane Device Action Command Bar: lifecycle controls for managed instances or read-only lock notice for discovered containers. -->
<script lang="ts">
	import { createMutation, useQueryClient } from '@tanstack/svelte-query';
	import AlertCircleIcon from '@lucide/svelte/icons/alert-circle';
	import CircleArrowUpIcon from '@lucide/svelte/icons/circle-arrow-up';
	import LockIcon from '@lucide/svelte/icons/lock';
	import PlayIcon from '@lucide/svelte/icons/play';
	import RotateCwIcon from '@lucide/svelte/icons/rotate-cw';
	import SlidersHorizontalIcon from '@lucide/svelte/icons/sliders-horizontal';
	import SquareIcon from '@lucide/svelte/icons/square';
	import TrashIcon from '@lucide/svelte/icons/trash';
	import { toast } from 'svelte-sonner';
	import { createIdempotencyKey, formatApiError } from '$lib/api/client';
	import {
		getFleetQueryKey,
		postInstanceActionMutation
	} from '$lib/api/generated/@tanstack/svelte-query.gen';
	import type {
		InstanceAction,
		InstanceResources,
		InstanceSummary,
		JobSummary,
		UpdateInstanceResourcesResponse
	} from '$lib/api/generated/types.gen';
	import Alert from '$lib/components/app/alert.svelte';
	import Button from '$lib/components/app/button.svelte';
	import Panel from '$lib/components/app/panel.svelte';
	import Spinner from '$lib/components/app/spinner.svelte';
	import StatusBadge from '$lib/components/app/status-badge.svelte';
	import EditResourcesDialog from '$lib/components/patterns/edit-resources-dialog.svelte';
	import RemoveInstanceDialog from '$lib/components/patterns/remove-instance-dialog.svelte';
	import UpdateInstanceDialog from '$lib/components/patterns/update-instance-dialog.svelte';
	import {
		formatDesiredState,
		formatInstanceAction,
		formatJobStatus
	} from '$lib/format';
	import { t } from '$lib/i18n';

	let {
		instance,
		hostNodeOffline = false,
		busy = false,
		savedResources = null,
		onJobEnqueued,
		onResourcesUpdated
	}: {
		instance: InstanceSummary;
		hostNodeOffline?: boolean;
		busy?: boolean;
		savedResources?: InstanceResources | null;
		onJobEnqueued?: (job: JobSummary) => void;
		onResourcesUpdated?: (response: UpdateInstanceResourcesResponse) => void;
	} = $props();

	const queryClient = useQueryClient();

	let removeDialogOpen = $state(false);
	let updateDialogOpen = $state(false);
	let resourcesDialogOpen = $state(false);
	let pendingAction = $state<InstanceAction | null>(null);
	let rawActionError = $state<unknown>(null);
	const actionError = $derived(rawActionError !== null ? formatApiError(rawActionError) : null);

	const actionMutation = createMutation(() => ({
		...postInstanceActionMutation()
	}));

	const isBusy = $derived(actionMutation.isPending || busy || instance.state === 'deleting');

	async function runAction(action: InstanceAction) {
		if (!instance.managed || isBusy) return;
		pendingAction = action;
		rawActionError = null;
		try {
			const response = await actionMutation.mutateAsync({
				path: { id: instance.id },
				body: { action },
				headers: {
					'Idempotency-Key': createIdempotencyKey(`web-${action}`)
				}
			});
			toast.success(
				t('toast.actionQueued', {
					action: formatInstanceAction(action),
					name: instance.name
				}),
				{
					description: t('toast.jobDetail', {
						id: response.job.id,
						status: formatJobStatus(response.job.status)
					})
				}
			);
			void queryClient.invalidateQueries({ queryKey: getFleetQueryKey() });
			onJobEnqueued?.(response.job);
		} catch (error) {
			rawActionError = error;
			const formatted = formatApiError(error);
			toast.error(
				formatted.code
					? t('toast.actionFailedWithCode', {
							action: formatInstanceAction(action),
							code: formatted.code
						})
					: t('toast.actionFailed', { action: formatInstanceAction(action) }),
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
		kicker="CMD // LIFECYCLE"
		title={t('actionsBar.title')}
		description={hostNodeOffline ? t('actionsBar.descOffline') : t('actionsBar.descOnline')}
	>
		{#snippet actions()}
			<div class="flex flex-wrap items-center gap-1.5">
				<StatusBadge kind="managed" value={true} />
				{#if instance.desired_state}
					<span
						class="border border-border bg-background px-1.5 py-0.5 font-mono text-[10px] text-muted-foreground"
					>
						{t('actionsBar.desired', { state: formatDesiredState(instance.desired_state) })}
					</span>
				{/if}
				{#if instance.revision != null && instance.revision > 0}
					<span
						class="border border-border bg-background px-1.5 py-0.5 font-mono text-[10px] text-foreground tabular-nums"
					>
						r{instance.revision}
					</span>
				{/if}
			</div>
		{/snippet}

		<div class="flex flex-col gap-3">
			<div class="grid grid-cols-2 gap-2 sm:flex sm:flex-wrap sm:items-center">
				<Button
					variant={instance.state === 'stopped' ? 'default' : 'outline'}
					size="sm"
					class="min-h-11 w-full font-mono text-[11px] uppercase tracking-[0.04em] sm:min-h-0 sm:h-7 sm:w-auto"
					disabled={isBusy || instance.state === 'running'}
					onclick={() => void runAction('start')}
				>
					{#if pendingAction === 'start'}
						<Spinner class="size-3" />
					{:else}
						<PlayIcon class="size-3" />
					{/if}
					<span>{t('actions.start')}</span>
				</Button>

				<Button
					variant="outline"
					size="sm"
					class="min-h-11 w-full font-mono text-[11px] uppercase tracking-[0.04em] sm:min-h-0 sm:h-7 sm:w-auto"
					disabled={isBusy || instance.state === 'stopped'}
					onclick={() => void runAction('stop')}
				>
					{#if pendingAction === 'stop'}
						<Spinner class="size-3" />
					{:else}
						<SquareIcon class="size-3" />
					{/if}
					<span>{t('actions.stop')}</span>
				</Button>

				<Button
					variant="outline"
					size="sm"
					class="min-h-11 w-full font-mono text-[11px] uppercase tracking-[0.04em] sm:min-h-0 sm:h-7 sm:w-auto"
					disabled={isBusy}
					onclick={() => void runAction('restart')}
				>
					{#if pendingAction === 'restart'}
						<Spinner class="size-3" />
					{:else}
						<RotateCwIcon class="size-3" />
					{/if}
					<span>{t('actions.restart')}</span>
				</Button>

				<Button
					variant="outline"
					size="sm"
					class="min-h-11 w-full font-mono text-[11px] uppercase tracking-[0.04em] sm:min-h-0 sm:h-7 sm:w-auto"
					disabled={isBusy}
					onclick={() => (updateDialogOpen = true)}
				>
					<CircleArrowUpIcon class="size-3" />
					<span>{t('actions.updateHermes')}</span>
				</Button>

				<Button
					variant="outline"
					size="sm"
					class="min-h-11 w-full font-mono text-[11px] uppercase tracking-[0.04em] sm:min-h-0 sm:h-7 sm:w-auto"
					disabled={isBusy}
					onclick={() => (resourcesDialogOpen = true)}
				>
					<SlidersHorizontalIcon class="size-3" />
					<span>{t('actions.editResources')}</span>
				</Button>

				<Button
					variant="destructive"
					size="sm"
					class="min-h-11 w-full font-mono text-[11px] uppercase tracking-[0.04em] sm:min-h-0 sm:h-7 sm:w-auto sm:ml-auto"
					disabled={isBusy}
					onclick={() => (removeDialogOpen = true)}
				>
					<TrashIcon class="size-3" />
					<span>{t('actions.remove')}</span>
				</Button>

				{#if busy && !actionMutation.isPending}
					<span
						class="col-span-2 inline-flex items-center gap-1.5 font-mono text-[11px] bp-warn-text sm:col-span-1"
					>
						<Spinner class="size-3" />
						<span>{t('actionsBar.jobInProgress')}</span>
					</span>
				{/if}
			</div>

			{#if actionError}
				<Alert
					variant="destructive"
					title={actionError.code
						? t('actionsBar.errorTitleWithCode', { code: actionError.code })
						: t('actionsBar.errorTitle')}
					description={actionError.message}
				>
					{#snippet icon()}
						<AlertCircleIcon />
					{/snippet}
					{#if actionError.details}
						<p class="mt-1 break-all font-mono text-[11px]">{actionError.details}</p>
					{/if}
					{#snippet action()}
						<Button variant="outline" size="xs" onclick={() => (rawActionError = null)}>
							{t('common.dismiss')}
						</Button>
					{/snippet}
				</Alert>
			{/if}
		</div>
	</Panel>

	<RemoveInstanceDialog
		bind:open={removeDialogOpen}
		{instance}
		onSubmitted={(job) => {
			rawActionError = null;
			onJobEnqueued?.(job);
		}}
	/>

	<UpdateInstanceDialog
		bind:open={updateDialogOpen}
		{instance}
		onSubmitted={(job) => {
			rawActionError = null;
			onJobEnqueued?.(job);
		}}
	/>

	<EditResourcesDialog
		bind:open={resourcesDialogOpen}
		{instance}
		{savedResources}
		onUpdated={(response) => {
			rawActionError = null;
			onResourcesUpdated?.(response);
		}}
	/>
{:else}
	<Alert
		title={t('actionsBar.unmanagedTitle')}
		description={t('actionsBar.unmanagedDesc')}
	>
		{#snippet icon()}
			<LockIcon />
		{/snippet}
	</Alert>
{/if}
