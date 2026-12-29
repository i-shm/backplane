<script lang="ts">
	import { createColumnHelper, renderSnippet } from '@tanstack/svelte-table';
	import ServerOffIcon from '@lucide/svelte/icons/server-off';
	import type { NodeStatus, NodeSummary } from '$lib/api/generated/types.gen';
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
	import {
		formatBytes,
		formatOsFamily,
		formatRelativeTime,
		formatRuntimeKind,
		formatTimestamp
	} from '$lib/format';

	let {
		nodes
	}: {
		nodes: NodeSummary[];
	} = $props();

	let search = $state('');
	let statusFilter = $state<string>('all');

	const statusOptions: ReadonlyArray<SelectOption> = [
		{ value: 'all', label: 'All statuses' },
		{ value: 'online', label: 'Online' },
		{ value: 'degraded', label: 'Degraded' },
		{ value: 'offline', label: 'Offline' }
	];

	const filteredNodes = $derived.by(() => {
		const term = search.trim().toLowerCase();
		return nodes.filter((node) => {
			if (statusFilter !== 'all' && node.status !== (statusFilter as NodeStatus)) {
				return false;
			}
			if (!term) return true;
			const haystack = [
				node.name,
				node.id,
				node.status,
				node.platform?.os ?? '',
				node.platform?.arch ?? '',
				node.platform?.tier ?? '',
				node.podman_version ?? '',
				node.agent_version
			]
				.join(' ')
				.toLowerCase();
			return haystack.includes(term);
		});
	});

	const hasActiveFilters = $derived(search.trim().length > 0 || statusFilter !== 'all');

	function clearFilters() {
		search = '';
		statusFilter = 'all';
	}

	const columnHelper = createColumnHelper<BackplaneTableFeatures, NodeSummary>();

	const columns = $derived([
		columnHelper.accessor('name', {
			header: 'Node',
			cell: (info) => renderSnippet(nodeNameCell, { node: info.row.original })
		}),
		columnHelper.accessor('status', {
			header: 'Status',
			cell: (info) => renderSnippet(nodeStatusCell, { status: info.getValue() })
		}),
		columnHelper.accessor((row) => row.platform?.tier ?? '', {
			id: 'tier',
			header: 'Tier',
			cell: (info) => renderSnippet(nodeTierCell, { node: info.row.original })
		}),
		columnHelper.accessor((row) => `${row.platform?.os ?? ''} ${row.platform?.arch ?? ''}`, {
			id: 'os',
			header: 'OS / Arch',
			cell: (info) => renderSnippet(nodeOsCell, { node: info.row.original })
		}),
		columnHelper.accessor(
			(row) => row.platform?.runtime_version ?? row.podman_version ?? '',
			{
				id: 'runtime',
				header: 'Runtime',
				cell: (info) => renderSnippet(nodeRuntimeCell, { node: info.row.original })
			}
		),
		columnHelper.accessor('cpu_count', {
			header: 'Capacity',
			cell: (info) => renderSnippet(nodeCapacityCell, { node: info.row.original })
		}),
		columnHelper.accessor('last_seen_at', {
			header: 'Last Seen',
			cell: (info) => renderSnippet(nodeLastSeenCell, { iso: info.getValue() })
		})
	]);
</script>

{#snippet nodeNameCell({ node }: { node: NodeSummary })}
	<div class="flex flex-col leading-tight">
		<span class="font-medium text-foreground">{node.name}</span>
		<span class="font-mono text-[11px] text-muted-foreground">
			agent {node.agent_version}
		</span>
	</div>
{/snippet}

{#snippet nodeStatusCell({ status }: { status: NodeStatus })}
	<StatusBadge kind="node" value={status} />
{/snippet}

{#snippet nodeTierCell({ node }: { node: NodeSummary })}
	{#if node.platform?.tier}
		<StatusBadge kind="tier" value={node.platform.tier} />
	{:else}
		<span class="text-muted-foreground">—</span>
	{/if}
{/snippet}

{#snippet nodeOsCell({ node }: { node: NodeSummary })}
	{#if node.platform}
		<div class="flex flex-col leading-tight">
			<span>{formatOsFamily(node.platform.os)}</span>
			<span class="font-mono text-[11px] text-muted-foreground">{node.platform.arch}</span>
		</div>
	{:else}
		<span class="text-muted-foreground">—</span>
	{/if}
{/snippet}

{#snippet nodeRuntimeCell({ node }: { node: NodeSummary })}
	{@const version = node.platform?.runtime_version ?? node.podman_version}
	<div class="flex flex-col leading-tight">
		<span>{formatRuntimeKind(node.platform?.runtime_kind)}</span>
		<span class="font-mono text-[11px] text-muted-foreground">
			{version ? `v${version.replace(/^v/i, '')}` : '—'}
		</span>
	</div>
{/snippet}

{#snippet nodeCapacityCell({ node }: { node: NodeSummary })}
	<div class="flex flex-col leading-tight tabular-nums">
		<span>{node.cpu_count} vCPU · {formatBytes(node.memory_total_bytes)}</span>
		<span class="text-[11px] text-muted-foreground">
			disk free {formatBytes(node.disk_available_bytes)}
		</span>
	</div>
{/snippet}

{#snippet nodeLastSeenCell({ iso }: { iso: string })}
	<div class="flex flex-col leading-tight tabular-nums" title={formatTimestamp(iso)}>
		<span>{formatRelativeTime(iso)}</span>
		<span class="font-mono text-[11px] text-muted-foreground">{formatTimestamp(iso)}</span>
	</div>
{/snippet}

<Panel
	title="Nodes ({filteredNodes.length}/{nodes.length})"
	description="Registered machines reporting capacity and platform capabilities via outbound heartbeats."
	noPadding
>
	{#snippet actions()}
		{#if nodes.length > 0}
			<div class="flex flex-wrap items-center gap-2">
				<Input
					bind:value={search}
					type="search"
					placeholder="Filter nodes..."
					aria-label="Filter nodes"
					class="w-44"
				/>
				<SelectFilter
					bind:value={statusFilter}
					options={statusOptions}
					ariaLabel="Filter nodes by status"
				/>
				{#if hasActiveFilters}
					<Button variant="ghost" size="sm" onclick={clearFilters}>Clear</Button>
				{/if}
			</div>
		{/if}
	{/snippet}

	{#if nodes.length === 0}
		<div class="p-3">
			<EmptyState
				title="No nodes registered"
				description="Start backplane-agent on a Linux or macOS host to send heartbeats to POST /api/v1/agents/heartbeat."
			>
				{#snippet icon()}
					<ServerOffIcon />
				{/snippet}
			</EmptyState>
		</div>
	{:else}
		<DataTable data={filteredNodes} {columns} initialSorting={[{ id: 'name', desc: false }]}>
			{#snippet empty()}
				<div class="flex items-center justify-between gap-2 py-2">
					<span class="text-xs text-muted-foreground">No nodes match the current filters.</span>
					<Button variant="outline" size="sm" onclick={clearFilters}>Reset filters</Button>
				</div>
			{/snippet}
		</DataTable>
	{/if}
</Panel>
