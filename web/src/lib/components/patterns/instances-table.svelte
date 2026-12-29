<script lang="ts">
	import { createMutation, useQueryClient } from '@tanstack/svelte-query';
	import { createColumnHelper, renderSnippet } from '@tanstack/svelte-table';
	import BoxIcon from '@lucide/svelte/icons/box';
	import EllipsisIcon from '@lucide/svelte/icons/ellipsis';
	import ExternalLinkIcon from '@lucide/svelte/icons/external-link';
	import PlayIcon from '@lucide/svelte/icons/play';
	import RotateCwIcon from '@lucide/svelte/icons/rotate-cw';
	import SquareIcon from '@lucide/svelte/icons/square';
	import TrashIcon from '@lucide/svelte/icons/trash';
	import { toast } from 'svelte-sonner';
	import { createIdempotencyKey, formatApiError } from '$lib/api/client';
	import {
		getFleetQueryKey,
		postInstanceActionMutation
	} from '$lib/api/generated/@tanstack/svelte-query.gen';
	import type {
		HealthStatus,
		InstanceAction,
		InstanceState,
		InstanceSummary,
		JobSummary,
		NodeSummary
	} from '$lib/api/generated/types.gen';
	import Button from '$lib/components/app/button.svelte';
	import DataTable, {
		type BackplaneTableFeatures
	} from '$lib/components/app/data-table.svelte';
	import EmptyState from '$lib/components/app/empty-state.svelte';
	import Input from '$lib/components/app/input.svelte';
	import Panel from '$lib/components/app/panel.svelte';
	import SelectFilter, {
		type SelectOption
	} from '$lib/components/app/select-filter.svelte';
	import Spinner from '$lib/components/app/spinner.svelte';
	import StatusBadge from '$lib/components/app/status-badge.svelte';
	import DeleteInstanceDialog from '$lib/components/patterns/delete-instance-dialog.svelte';
	import * as DropdownMenu from '$lib/components/ui/dropdown-menu/index.js';
	import { formatInstanceAction, formatRelativeTime, formatTimestamp } from '$lib/format';

	let {
		instances,
		nodes,
		onJobStarted
	}: {
		instances: InstanceSummary[];
		nodes: NodeSummary[];
		onJobStarted?: (job: JobSummary, instanceName: string) => void;
	} = $props();

	const queryClient = useQueryClient();

	let search = $state('');
	let stateFilter = $state<string>('all');
	let pendingInstanceId = $state<string | null>(null);
	let deleteTarget = $state<InstanceSummary | null>(null);
	let deleteDialogOpen = $state(false);

	const actionMutation = createMutation(() => ({
		...postInstanceActionMutation()
	}));

	async function triggerRowAction(instance: InstanceSummary, action: InstanceAction) {
		if (instance.managed !== true || actionMutation.isPending) return;
		pendingInstanceId = instance.id;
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
			onJobStarted?.(response.job, instance.name);
		} catch (error) {
			const formatted = formatApiError(error);
			toast.error(
				formatted.code
					? `${formatInstanceAction(action)} failed (${formatted.code})`
					: `${formatInstanceAction(action)} failed`,
				{
					description: formatted.message
				}
			);
		} finally {
			pendingInstanceId = null;
		}
	}

	function requestDelete(instance: InstanceSummary) {
		deleteTarget = instance;
		deleteDialogOpen = true;
	}

	const stateOptions: ReadonlyArray<SelectOption> = [
		{ value: 'all', label: 'All states' },
		{ value: 'running', label: 'Running' },
		{ value: 'degraded', label: 'Degraded' },
		{ value: 'stopped', label: 'Stopped' },
		{ value: 'failed', label: 'Failed' },
		{ value: 'pending', label: 'Pending' },
		{ value: 'provisioning', label: 'Provisioning' },
		{ value: 'deleting', label: 'Deleting' }
	];

	const nodeById = $derived.by(() => {
		const map = new Map<string, NodeSummary>();
		for (const node of nodes) {
			map.set(node.id, node);
		}
		return map;
	});

	const filteredInstances = $derived.by(() => {
		const term = search.trim().toLowerCase();
		return instances.filter((instance) => {
			if (stateFilter !== 'all' && instance.state !== (stateFilter as InstanceState)) {
				return false;
			}
			if (!term) return true;
			const nodeName = nodeById.get(instance.node_id)?.name ?? instance.node_id;
			const haystack = [
				instance.name,
				instance.id,
				nodeName,
				instance.managed ? 'managed' : 'unmanaged',
				instance.state,
				instance.health,
				instance.image,
				instance.url ?? ''
			]
				.join(' ')
				.toLowerCase();
			return haystack.includes(term);
		});
	});

	const hasActiveFilters = $derived(search.trim().length > 0 || stateFilter !== 'all');

	function clearFilters() {
		search = '';
		stateFilter = 'all';
	}

	const columnHelper = createColumnHelper<BackplaneTableFeatures, InstanceSummary>();

	const columns = $derived([
		columnHelper.accessor('name', {
			header: 'Instance',
			cell: (info) => renderSnippet(instanceNameCell, { instance: info.row.original })
		}),
		columnHelper.accessor((row) => nodeById.get(row.node_id)?.name ?? row.node_id, {
			id: 'node',
			header: 'Node',
			cell: (info) => renderSnippet(instanceNodeCell, { nodeId: info.row.original.node_id })
		}),
		columnHelper.accessor((row) => (row.managed ? 'managed' : 'unmanaged'), {
			id: 'managed',
			header: 'Ownership',
			cell: (info) =>
				renderSnippet(instanceManagedCell, { managed: Boolean(info.row.original.managed) })
		}),
		columnHelper.accessor('state', {
			header: 'State',
			cell: (info) => renderSnippet(instanceStateCell, { state: info.getValue() })
		}),
		columnHelper.accessor('health', {
			header: 'Health',
			cell: (info) => renderSnippet(instanceHealthCell, { health: info.getValue() })
		}),
		columnHelper.accessor('image', {
			header: 'Image',
			cell: (info) => renderSnippet(instanceImageCell, { image: info.getValue() })
		}),
		columnHelper.accessor((row) => row.url ?? '', {
			id: 'url',
			header: 'URL',
			cell: (info) => renderSnippet(instanceUrlCell, { url: info.row.original.url })
		}),
		columnHelper.accessor('updated_at', {
			header: 'Updated',
			cell: (info) => renderSnippet(instanceUpdatedCell, { iso: info.getValue() })
		}),
		columnHelper.display({
			id: 'actions',
			header: 'Actions',
			enableSorting: false,
			cell: (info) => renderSnippet(instanceActionsCell, { instance: info.row.original })
		})
	]);
</script>

{#snippet instanceNameCell({ instance }: { instance: InstanceSummary })}
	<div class="flex flex-col leading-tight">
		<a
			href={`/instances/${encodeURIComponent(instance.id)}`}
			class="font-medium text-foreground underline-offset-2 hover:underline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
		>
			{instance.name}
		</a>
		<span class="font-mono text-[11px] text-muted-foreground">{instance.id}</span>
	</div>
{/snippet}

{#snippet instanceNodeCell({ nodeId }: { nodeId: string })}
	{@const host = nodeById.get(nodeId)}
	{#if host}
		<div class="flex items-center gap-1.5">
			<span>{host.name}</span>
			{#if host.status !== 'online'}
				<StatusBadge kind="node" value={host.status} />
			{/if}
		</div>
	{:else}
		<span class="font-mono text-[11px] text-muted-foreground">{nodeId}</span>
	{/if}
{/snippet}

{#snippet instanceManagedCell({ managed }: { managed: boolean })}
	<StatusBadge kind="managed" value={managed} />
{/snippet}

{#snippet instanceStateCell({ state }: { state: InstanceState })}
	<StatusBadge kind="instance" value={state} />
{/snippet}

{#snippet instanceHealthCell({ health }: { health: HealthStatus })}
	<StatusBadge kind="health" value={health} />
{/snippet}

{#snippet instanceImageCell({ image }: { image: string })}
	<span class="block max-w-64 truncate font-mono text-[11px] text-foreground" title={image}>
		{image}
	</span>
{/snippet}

{#snippet instanceUrlCell({ url }: { url?: string | null })}
	{#if url}
		<a
			href={url}
			target="_blank"
			rel="noopener noreferrer"
			class="inline-flex max-w-56 items-center gap-1 truncate font-mono text-[11px] text-foreground underline underline-offset-2 hover:text-muted-foreground"
			title={url}
		>
			<span class="truncate">{url}</span>
			<ExternalLinkIcon class="size-3 shrink-0" />
		</a>
	{:else}
		<span class="text-muted-foreground">—</span>
	{/if}
{/snippet}

{#snippet instanceUpdatedCell({ iso }: { iso: string })}
	<span class="text-[11px] text-muted-foreground tabular-nums" title={formatTimestamp(iso)}>
		{formatRelativeTime(iso)}
	</span>
{/snippet}

{#snippet instanceActionsCell({ instance }: { instance: InstanceSummary })}
	{#if instance.managed === true}
		{@const isRowBusy =
			pendingInstanceId === instance.id ||
			actionMutation.isPending ||
			instance.state === 'deleting'}
		<DropdownMenu.Root>
			<DropdownMenu.Trigger>
				{#snippet child({ props })}
					<Button
						variant="ghost"
						size="xs"
						class="size-6 p-0"
						disabled={isRowBusy}
						aria-label={`Actions for ${instance.name}`}
						{...props}
					>
						{#if pendingInstanceId === instance.id}
							<Spinner class="size-3" />
						{:else}
							<EllipsisIcon class="size-3.5" />
						{/if}
					</Button>
				{/snippet}
			</DropdownMenu.Trigger>
			<DropdownMenu.Content
				align="end"
				class="w-36 rounded-none border border-border ring-0 shadow-none"
			>
				<DropdownMenu.Item
					class="rounded-none text-xs"
					disabled={isRowBusy || instance.state === 'running'}
					onSelect={() => void triggerRowAction(instance, 'start')}
				>
					<PlayIcon class="size-3" />
					<span>Start</span>
				</DropdownMenu.Item>
				<DropdownMenu.Item
					class="rounded-none text-xs"
					disabled={isRowBusy || instance.state === 'stopped'}
					onSelect={() => void triggerRowAction(instance, 'stop')}
				>
					<SquareIcon class="size-3" />
					<span>Stop</span>
				</DropdownMenu.Item>
				<DropdownMenu.Item
					class="rounded-none text-xs"
					disabled={isRowBusy}
					onSelect={() => void triggerRowAction(instance, 'restart')}
				>
					<RotateCwIcon class="size-3" />
					<span>Restart</span>
				</DropdownMenu.Item>
				<DropdownMenu.Separator />
				<DropdownMenu.Item
					variant="destructive"
					class="rounded-none text-xs"
					disabled={isRowBusy}
					onSelect={() => requestDelete(instance)}
				>
					<TrashIcon class="size-3" />
					<span>Delete</span>
				</DropdownMenu.Item>
			</DropdownMenu.Content>
		</DropdownMenu.Root>
	{:else}
		<span class="text-[11px] text-muted-foreground" title="Unmanaged container (read-only)">
			—
		</span>
	{/if}
{/snippet}

<Panel
	title="Instances ({filteredInstances.length}/{instances.length})"
	description="Backplane-managed and discovered Hermes containers across registered nodes."
	noPadding
>
	{#snippet actions()}
		{#if instances.length > 0}
			<div class="flex flex-wrap items-center gap-2">
				<Input
					bind:value={search}
					type="search"
					placeholder="Filter instances..."
					aria-label="Filter instances"
					class="w-44"
				/>
				<SelectFilter
					bind:value={stateFilter}
					options={stateOptions}
					ariaLabel="Filter instances by state"
				/>
				{#if hasActiveFilters}
					<Button variant="ghost" size="sm" onclick={clearFilters}>Clear</Button>
				{/if}
			</div>
		{/if}
	{/snippet}

	{#if instances.length === 0}
		<div class="p-3">
			<EmptyState
				title="No instances discovered"
				description="No Hermes containers have been reported by active node agents yet."
			>
				{#snippet icon()}
					<BoxIcon />
				{/snippet}
			</EmptyState>
		</div>
	{:else}
		<DataTable data={filteredInstances} {columns} initialSorting={[{ id: 'name', desc: false }]}>
			{#snippet empty()}
				<div class="flex items-center justify-between gap-2 py-2">
					<span class="text-xs text-muted-foreground">
						No instances match the current filters.
					</span>
					<Button variant="outline" size="sm" onclick={clearFilters}>Reset filters</Button>
				</div>
			{/snippet}
		</DataTable>
	{/if}
</Panel>

<DeleteInstanceDialog
	bind:open={deleteDialogOpen}
	instance={deleteTarget}
	pending={actionMutation.isPending}
	onConfirm={(target) => void triggerRowAction(target, 'delete')}
/>
