<!-- Signal Backplane Node Bus Rail: renders registered hosts as hardware bus rails with live LEDs, resource readouts, heartbeat telemetry, and active signal-link highlighting. -->
<script lang="ts">
	import ServerOffIcon from '@lucide/svelte/icons/server-off';
	import type { InstanceSummary, NodeStatus, NodeSummary } from '$lib/api/generated/types.gen';
	import Button from '$lib/components/app/button.svelte';
	import EmptyState from '$lib/components/app/empty-state.svelte';
	import Input from '$lib/components/app/input.svelte';
	import Panel from '$lib/components/app/panel.svelte';
	import SelectFilter, {
		type SelectOption
	} from '$lib/components/app/select-filter.svelte';
	import StatusBadge from '$lib/components/app/status-badge.svelte';
	import StatusLed from '$lib/components/app/status-led.svelte';
	import {
		formatBytes,
		formatNodeSlotNumber,
		formatNodeStatus,
		formatNumber,
		formatOsFamily,
		formatRelativeTime,
		formatRuntimeKind,
		formatTimestamp,
		type SemanticTone
	} from '$lib/format';
	import { t } from '$lib/i18n';

	let {
		nodes,
		instances = [],
		selectedNodeId = null,
		linkedNodeId = null,
		linkedInstanceName = null,
		onSelectNode
	}: {
		nodes: NodeSummary[];
		instances?: ReadonlyArray<InstanceSummary>;
		selectedNodeId?: string | null;
		linkedNodeId?: string | null;
		linkedInstanceName?: string | null;
		onSelectNode?: (nodeId: string) => void;
	} = $props();

	let search = $state('');
	let statusFilter = $state<string>('all');

	const statusOptions = $derived<ReadonlyArray<SelectOption>>([
		{ value: 'all', label: t('nodes.filter.allStatuses') },
		{ value: 'online', label: formatNodeStatus('online') },
		{ value: 'degraded', label: formatNodeStatus('degraded') },
		{ value: 'offline', label: formatNodeStatus('offline') }
	]);

	const slotByNodeId = $derived.by(() => {
		const map = new Map<string, string>();
		nodes.forEach((node, idx) => {
			map.set(node.id, formatNodeSlotNumber(idx));
		});
		return map;
	});

	const instanceCountsByNodeId = $derived.by(() => {
		const map = new Map<string, { total: number; running: number }>();
		for (const item of instances) {
			const entry = map.get(item.node_id) ?? { total: 0, running: 0 };
			entry.total += 1;
			if (item.state === 'running') {
				entry.running += 1;
			}
			map.set(item.node_id, entry);
		}
		return map;
	});

	const filteredNodes = $derived.by(() => {
		const term = search.trim().toLowerCase();
		return nodes.filter((node) => {
			if (statusFilter !== 'all' && node.status !== (statusFilter as NodeStatus)) {
				return false;
			}
			if (!term) return true;
			const slot = slotByNodeId.get(node.id) ?? '';
			const haystack = [
				node.name,
				node.id,
				`node ${slot}`,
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

	function nodeLedTone(status: NodeStatus): SemanticTone {
		switch (status) {
			case 'online':
				return 'ok';
			case 'degraded':
				return 'warn';
			case 'offline':
				return 'error';
		}
	}
</script>

<Panel
	kicker={t('bus.nodeRailKicker')}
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
					class="min-h-9 w-full font-mono text-[11px] md:min-h-0 md:w-40"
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
	{:else if filteredNodes.length === 0}
		<div class="flex flex-col gap-2.5 p-3 sm:flex-row sm:items-center sm:justify-between">
			<span class="font-mono text-xs text-muted-foreground">{t('nodes.empty.filtered')}</span>
			<Button variant="outline" size="sm" class="min-h-10 sm:min-h-0" onclick={clearFilters}>
				{t('common.resetFilters')}
			</Button>
		</div>
	{:else}
		<div
			class="grid grid-cols-1 gap-px bg-border md:grid-cols-2 xl:grid-cols-3"
		>
			{#each filteredNodes as node (node.id)}
				{@const slot = slotByNodeId.get(node.id) ?? '01'}
				{@const runtimeVersion = node.platform?.runtime_version ?? node.podman_version}
				{@const isOffline = node.status === 'offline'}
				{@const isSelected = selectedNodeId === node.id}
				{@const isLinked = linkedNodeId === node.id}
				{@const counts = instanceCountsByNodeId.get(node.id) ?? { total: 0, running: 0 }}
				<button
					type="button"
					aria-pressed={isSelected}
					aria-label={t('bus.filterByNodeAria', { name: node.name })}
					onclick={() => onSelectNode?.(node.id)}
					class="bp-transition group relative flex min-w-0 flex-col gap-2.5 bg-card p-3 text-left outline-none hover:bg-accent/50 focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring {isSelected ||
					isLinked
						? 'bg-[var(--bp-signal-dim)]'
						: ''}"
				>
					<!-- Top 2px bus rail signal indicator -->
					<span
						aria-hidden="true"
						class="bp-transition absolute inset-x-0 top-0 h-0.5 {isSelected || isLinked
							? 'bg-primary'
							: isOffline
								? 'bg-destructive'
								: node.status === 'degraded'
									? 'bg-[var(--bp-warn)]'
									: 'bg-transparent group-hover:bg-[var(--bp-border-strong)]'}"
					></span>

					<!-- Rail Header: NODE 01 + Name + Status LED + Badges -->
					<div class="flex min-w-0 items-start justify-between gap-2">
						<div class="flex min-w-0 flex-col gap-1">
							<div class="flex flex-wrap items-center gap-1.5">
								<span
									class="inline-flex items-center gap-1.5 border px-1.5 py-0.5 font-mono text-[10px] font-semibold uppercase tracking-[0.08em] {isSelected ||
									isLinked
										? 'border-primary text-primary'
										: 'border-border bg-background text-muted-foreground'}"
								>
									<StatusLed
										tone={nodeLedTone(node.status)}
										pulse={node.status !== 'offline'}
										size="xs"
									/>
									<span>{t('bus.nodeSlot', { slot })}</span>
								</span>
								<span class="truncate text-xs font-semibold tracking-tight text-foreground">
									{node.name}
								</span>
							</div>
							<span class="truncate font-mono text-[10px] text-muted-foreground">
								{t('nodes.agentVersion', { version: node.agent_version })} · {node.id.slice(0, 8)}
							</span>
						</div>

						<div class="flex shrink-0 flex-wrap items-center justify-end gap-1">
							{#if isSelected}
								<span
									class="border border-primary bg-primary px-1.5 py-0.5 font-mono text-[9px] font-semibold uppercase tracking-[0.06em] text-primary-foreground"
								>
									{t('bus.filterActive')}
								</span>
							{:else if isLinked}
								<span
									class="border border-primary px-1.5 py-0.5 font-mono text-[9px] font-semibold uppercase tracking-[0.06em] bp-signal-text"
								>
									{t('bus.linkedSignal')}
								</span>
							{/if}
							<StatusBadge kind="node" value={node.status} />
							{#if node.platform?.tier}
								<StatusBadge kind="tier" value={node.platform.tier} />
							{/if}
						</div>
					</div>

					<!-- Dense Technical Readouts -->
					<dl class="grid grid-cols-2 gap-x-3 gap-y-1.5 border-t border-border pt-2 font-mono text-[11px] tabular-nums">
						<div class="flex min-w-0 flex-col gap-0.5">
							<dt class="bp-kicker">{t('nodes.col.capacity')}</dt>
							<dd class="truncate text-foreground">
								{t('nodes.capacity.vcpuMem', {
									cpus: formatNumber(node.cpu_count),
									memory: formatBytes(node.memory_total_bytes)
								})}
							</dd>
							{#if node.disk_available_bytes != null}
								<dd class="truncate text-[10px] text-muted-foreground">
									{t('nodes.capacity.diskFree', {
										size: formatBytes(node.disk_available_bytes)
									})}
								</dd>
							{/if}
						</div>

						<div class="flex min-w-0 flex-col gap-0.5">
							<dt class="bp-kicker">{t('nodes.col.runtime')}</dt>
							<dd class="truncate text-foreground">
								{node.platform
									? `${formatOsFamily(node.platform.os)}/${node.platform.arch}`
									: '—'}
							</dd>
							<dd class="truncate text-[10px] text-muted-foreground">
								{formatRuntimeKind(node.platform?.runtime_kind)}
								{#if runtimeVersion}
									· v{runtimeVersion.replace(/^v/i, '')}
								{/if}
							</dd>
						</div>
					</dl>

					<!-- Bus Footer: Docked modules + Heartbeat + Active Signal Pin -->
					<div
						class="flex flex-wrap items-center justify-between gap-2 border-t border-border pt-2 font-mono text-[10px] tabular-nums"
					>
						<span class="inline-flex items-center gap-1.5 text-muted-foreground">
							<span class="text-foreground">
								{t('bus.modulesDocked', {
									running: formatNumber(counts.running),
									total: formatNumber(counts.total)
								})}
							</span>
							{#if isLinked && linkedInstanceName}
								<span class="truncate bp-signal-text">→ {linkedInstanceName}</span>
							{/if}
						</span>

						<span
							class="truncate {isOffline ? 'font-medium bp-danger-text' : 'text-muted-foreground'}"
							title={formatTimestamp(node.last_seen_at)}
						>
							{#if isOffline}
								{t('nodes.heartbeat.stale')}
							{:else}
								{formatRelativeTime(node.last_seen_at)}
							{/if}
						</span>
					</div>

					<!-- Bottom bus signal connector pin when linked to a selected/hovered instance -->
					{#if isLinked}
						<span
							aria-hidden="true"
							class="absolute bottom-0 left-6 h-1.5 w-0.5 bg-primary"
						></span>
					{/if}
				</button>
			{/each}
		</div>
	{/if}
</Panel>
