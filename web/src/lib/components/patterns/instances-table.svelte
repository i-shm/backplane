<script lang="ts">
	import { createColumnHelper, renderSnippet } from '@tanstack/svelte-table';
	import BoxIcon from '@lucide/svelte/icons/box';
	import ExternalLinkIcon from '@lucide/svelte/icons/external-link';
	import type {
		HealthStatus,
		InstanceState,
		InstanceSummary,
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
	import StatusBadge from '$lib/components/app/status-badge.svelte';
	import { formatRelativeTime, formatTimestamp } from '$lib/format';

	let {
		instances,
		nodes
	}: {
		instances: InstanceSummary[];
		nodes: NodeSummary[];
	} = $props();

	let search = $state('');
	let stateFilter = $state<string>('all');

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

<Panel
	title="Instances ({filteredInstances.length}/{instances.length})"
	description="Discovered Hermes containers across managed nodes. Read-only view in Phase 1."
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
