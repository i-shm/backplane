<script lang="ts">
	import type { FleetSummary, InstanceSummary } from '$lib/api/generated/types.gen';
	import { formatNumber } from '$lib/format';
	import { t } from '$lib/i18n';
	import Skeleton from './skeleton.svelte';

	let {
		summary,
		instances = [],
		loading = false
	}: {
		summary?: FleetSummary | null;
		instances?: ReadonlyArray<InstanceSummary>;
		loading?: boolean;
	} = $props();

	const metrics = $derived.by(() => {
		if (!summary) return [];

		const managedCount = instances.filter((item) => item.managed === true).length;
		const discoveredCount = Math.max(0, summary.total_instances - managedCount);
		const stoppedCount = instances.filter((item) => item.state === 'stopped').length;
		const otherCount = Math.max(
			0,
			summary.total_instances -
				summary.running_instances -
				stoppedCount -
				summary.degraded_instances
		);

		return [
			{
				id: 'nodes',
				label: t('summary.nodes.label'),
				value: `${formatNumber(summary.online_nodes)} / ${formatNumber(summary.total_nodes)}`,
				sub: t('summary.nodes.sub', {
					online: formatNumber(summary.online_nodes),
					offline: formatNumber(summary.offline_nodes)
				}),
				tone: summary.offline_nodes > 0 ? 'warn' : 'default'
			},
			{
				id: 'instances',
				label: t('summary.instances.label'),
				value: formatNumber(summary.total_instances),
				sub: t('summary.instances.sub', {
					managed: formatNumber(managedCount),
					discovered: formatNumber(discoveredCount)
				}),
				tone: 'default'
			},
			{
				id: 'managed',
				label: t('summary.managed.label'),
				value: formatNumber(managedCount),
				sub: t('summary.managed.sub', {
					discovered: formatNumber(discoveredCount)
				}),
				tone: 'default'
			},
			{
				id: 'runState',
				label: t('summary.runState.label'),
				value: `${formatNumber(summary.running_instances)} / ${formatNumber(stoppedCount)}`,
				sub:
					otherCount > 0
						? t('summary.runState.subWithOther', {
								running: formatNumber(summary.running_instances),
								stopped: formatNumber(stoppedCount),
								other: formatNumber(otherCount)
							})
						: t('summary.runState.sub', {
								running: formatNumber(summary.running_instances),
								stopped: formatNumber(stoppedCount)
							}),
				tone: 'default'
			},
			{
				id: 'degraded',
				label: t('summary.degraded.label'),
				value: formatNumber(summary.degraded_instances),
				sub:
					summary.degraded_instances > 0
						? t('summary.degraded.attention')
						: t('summary.degraded.clear'),
				tone: summary.degraded_instances > 0 ? 'error' : 'muted'
			}
		] as const;
	});
</script>

<div class="grid grid-cols-2 gap-px border border-border bg-border sm:grid-cols-3 lg:grid-cols-5">
	{#if loading}
		{#each [0, 1, 2, 3, 4] as idx (idx)}
			<div
				class="flex flex-col gap-1.5 bg-card p-3 {idx === 4
					? 'col-span-2 sm:col-span-2 lg:col-span-1'
					: ''}"
			>
				<Skeleton class="h-3 w-20" />
				<Skeleton class="h-6 w-14" />
				<Skeleton class="h-3 w-28" />
			</div>
		{/each}
	{:else}
		{#each metrics as item, idx (item.id)}
			<div
				class="flex min-w-0 flex-col gap-0.5 bg-card p-3 {idx === 4
					? 'col-span-2 sm:col-span-2 lg:col-span-1'
					: ''}"
			>
				<span class="truncate text-[11px] font-medium text-muted-foreground">{item.label}</span>
				<span
					class="text-lg font-semibold leading-tight tracking-tight tabular-nums {item.tone ===
					'error'
						? 'text-destructive'
						: 'text-foreground'}"
				>
					{item.value}
				</span>
				<span class="break-words text-[11px] text-muted-foreground tabular-nums">{item.sub}</span>
			</div>
		{/each}
	{/if}
</div>
