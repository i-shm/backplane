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
		formatNodeStatus,
		formatNumber,
		formatOsFamily,
		formatRelativeTime,
		formatRuntimeKind,
		formatTimestamp
	} from '$lib/format';
	import { t } from '$lib/i18n';

	let {
		nodes
	}: {
		nodes: NodeSummary[];
	} = $props();

	let search = $state('');
	let statusFilter = $state<string>('all');

	const statusOptions = $derived<ReadonlyArray<SelectOption>>([
		{ value: 'all', label: t('nodes.filter.allStatuses') },
		{ value: 'online', label: formatNodeStatus('online') },
		{ value: 'degraded', label: formatNodeStatus('degraded') },
		{ value: 'offline', label: formatNodeStatus('offline') }
	]);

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
				formatNodeStatus(node.status),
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
			header: t('nodes.col.node'),
			cell: (info) => renderSnippet(nodeNameCell, { node: info.row.original })
		}),
		columnHelper.accessor('status', {
			header: t('nodes.col.status'),
			cell: (info) => renderSnippet(nodeStatusCell, { status: info.getValue() })
		}),
		columnHelper.accessor((row) => row.platform?.tier ?? '', {
			id: 'tier',
			header: t('nodes.col.tier'),
			cell: (info) => renderSnippet(nodeTierCell, { node: info.row.original })
		}),
		columnHelper.accessor((row) => `${row.platform?.os ?? ''} ${row.platform?.arch ?? ''}`, {
			id: 'os',
			header: t('nodes.col.platform'),
			cell: (info) => renderSnippet(nodeOsCell, { node: info.row.original })
		}),
		columnHelper.accessor(
			(row) => row.platform?.runtime_version ?? row.podman_version ?? '',
			{
				id: 'runtime',
				header: t('nodes.col.runtime'),
				cell: (info) => renderSnippet(nodeRuntimeCell, { node: info.row.original })
			}
		),
		columnHelper.accessor('cpu_count', {
			header: t('nodes.col.capacity'),
			cell: (info) => renderSnippet(nodeCapacityCell, { node: info.row.original })
		}),
		columnHelper.accessor('last_seen_at', {
			header: t('nodes.col.lastHeartbeat'),
			cell: (info) => renderSnippet(nodeLastSeenCell, { node: info.row.original })
		})
	]);
</script>

{#snippet nodeNameCell({ node }: { node: NodeSummary })}
	<div class="flex flex-col leading-tight">
		<span class="font-medium text-foreground">{node.name}</span>
		<span class="font-mono text-[11px] text-muted-foreground">
			{t('nodes.agentVersion', { version: node.agent_version })}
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
		<span>
			{t('nodes.capacity.vcpuMem', {
				cpus: formatNumber(node.cpu_count),
				memory: formatBytes(node.memory_total_bytes)
			})}
		</span>
		{#if node.disk_available_bytes != null}
			<span class="text-[11px] text-muted-foreground">
				{t('nodes.capacity.diskFree', { size: formatBytes(node.disk_available_bytes) })}
			</span>
		{/if}
	</div>
{/snippet}

{#snippet nodeLastSeenCell({ node }: { node: NodeSummary })}
	{@const isOffline = node.status === 'offline'}
	<div class="flex flex-col leading-tight tabular-nums" title={formatTimestamp(node.last_seen_at)}>
		<span class={isOffline ? 'font-medium text-destructive' : ''}>
			{formatRelativeTime(node.last_seen_at)}
		</span>
		{#if isOffline}
			<span class="text-[11px] text-destructive">{t('nodes.heartbeat.stale')}</span>
		{:else}
			<span class="font-mono text-[11px] text-muted-foreground">
				{formatTimestamp(node.last_seen_at)}
			</span>
		{/if}
	</div>
{/snippet}

<Panel
	title={t('nodes.title', {
		shown: formatNumber(filteredNodes.length),
		total: formatNumber(nodes.length)
	})}
	description={t('nodes.description')}
	noPadding
>
	{#snippet actions()}
		{#if nodes.length > 0}
			<div
				class="grid w-full grid-cols-1 gap-2 sm:grid-cols-2 md:flex md:w-auto md:flex-wrap md:items-center"
			>
				<Input
					bind:value={search}
					type="search"
					placeholder={t('nodes.filter.searchPlaceholder')}
					aria-label={t('nodes.filter.searchAria')}
					class="min-h-9 w-full md:min-h-0 md:w-44"
				/>
				<SelectFilter
					bind:value={statusFilter}
					options={statusOptions}
					ariaLabel={t('nodes.filter.statusAria')}
				/>
				{#if hasActiveFilters}
					<Button
						variant="ghost"
						size="sm"
						class="min-h-9 w-full sm:col-span-2 md:min-h-0 md:w-auto"
						onclick={clearFilters}
					>
						{t('common.clear')}
					</Button>
				{/if}
			</div>
		{/if}
	{/snippet}

	{#if nodes.length === 0}
		<div class="p-3">
			<EmptyState title={t('nodes.empty.title')} description={t('nodes.empty.description')}>
				{#snippet icon()}
					<ServerOffIcon />
				{/snippet}
			</EmptyState>
		</div>
	{:else}
		<!-- Desktop table (md+) -->
		<div class="hidden md:block">
			<DataTable data={filteredNodes} {columns} initialSorting={[{ id: 'name', desc: false }]}>
				{#snippet empty()}
					<div class="flex items-center justify-between gap-2 py-2">
						<span class="text-xs text-muted-foreground">{t('nodes.empty.filtered')}</span>
						<Button variant="outline" size="sm" onclick={clearFilters}>
							{t('common.resetFilters')}
						</Button>
					</div>
				{/snippet}
			</DataTable>
		</div>

		<!-- Mobile stacked cards (< md) -->
		<div class="divide-y divide-border md:hidden">
			{#if filteredNodes.length === 0}
				<div class="flex flex-col gap-2.5 p-3">
					<span class="text-xs text-muted-foreground">{t('nodes.empty.filtered')}</span>
					<Button variant="outline" size="sm" class="min-h-11 w-full" onclick={clearFilters}>
						{t('common.resetFilters')}
					</Button>
				</div>
			{:else}
				{#each filteredNodes as node (node.id)}
					{@const runtimeVersion = node.platform?.runtime_version ?? node.podman_version}
					{@const isOffline = node.status === 'offline'}
					<article class="flex min-w-0 flex-col gap-2 p-3">
						<div class="flex min-w-0 flex-wrap items-start justify-between gap-2">
							<div class="flex min-w-0 flex-col leading-tight">
								<span class="break-words text-xs font-semibold text-foreground">{node.name}</span>
								<span class="break-all font-mono text-[11px] text-muted-foreground">
									{t('nodes.agentVersion', { version: node.agent_version })}
								</span>
							</div>
							<div class="flex flex-wrap items-center gap-1.5">
								<StatusBadge kind="node" value={node.status} />
								{#if node.platform?.tier}
									<StatusBadge kind="tier" value={node.platform.tier} />
								{/if}
							</div>
						</div>

						<dl class="grid grid-cols-2 gap-x-3 gap-y-2 border-t border-border pt-2 text-xs">
							<div class="flex min-w-0 flex-col gap-0.5">
								<dt class="text-[11px] text-muted-foreground">{t('nodes.col.platform')}</dt>
								<dd class="min-w-0 text-foreground">
									{#if node.platform}
										<span class="block truncate">{formatOsFamily(node.platform.os)}</span>
										<span class="block truncate font-mono text-[11px] text-muted-foreground">
											{node.platform.arch}
										</span>
									{:else}
										<span class="text-muted-foreground">—</span>
									{/if}
								</dd>
							</div>

							<div class="flex min-w-0 flex-col gap-0.5">
								<dt class="text-[11px] text-muted-foreground">{t('nodes.col.runtime')}</dt>
								<dd class="min-w-0 text-foreground">
									<span class="block truncate">{formatRuntimeKind(node.platform?.runtime_kind)}</span>
									<span class="block truncate font-mono text-[11px] text-muted-foreground">
										{runtimeVersion ? `v${runtimeVersion.replace(/^v/i, '')}` : '—'}
									</span>
								</dd>
							</div>

							<div class="flex min-w-0 flex-col gap-0.5 tabular-nums">
								<dt class="text-[11px] text-muted-foreground">{t('nodes.col.capacity')}</dt>
								<dd class="min-w-0 text-foreground">
									<span class="block break-words">
										{t('nodes.capacity.vcpuMem', {
											cpus: formatNumber(node.cpu_count),
											memory: formatBytes(node.memory_total_bytes)
										})}
									</span>
									{#if node.disk_available_bytes != null}
										<span class="block break-words text-[11px] text-muted-foreground">
											{t('nodes.capacity.diskFree', {
												size: formatBytes(node.disk_available_bytes)
											})}
										</span>
									{/if}
								</dd>
							</div>

							<div class="flex min-w-0 flex-col gap-0.5 tabular-nums">
								<dt class="text-[11px] text-muted-foreground">{t('nodes.col.lastHeartbeat')}</dt>
								<dd class="min-w-0" title={formatTimestamp(node.last_seen_at)}>
									<span class="block {isOffline ? 'font-medium text-destructive' : 'text-foreground'}">
										{formatRelativeTime(node.last_seen_at)}
									</span>
									{#if isOffline}
										<span class="block break-words text-[11px] text-destructive">
											{t('nodes.heartbeat.stale')}
										</span>
									{:else}
										<span class="block truncate font-mono text-[11px] text-muted-foreground">
											{formatTimestamp(node.last_seen_at)}
										</span>
									{/if}
								</dd>
							</div>
						</dl>
					</article>
				{/each}
			{/if}
		</div>
	{/if}
</Panel>
