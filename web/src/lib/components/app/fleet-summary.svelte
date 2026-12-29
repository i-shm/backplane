<script lang="ts">
	import type { FleetSummary } from '$lib/api/generated/types.gen';
	import Skeleton from './skeleton.svelte';

	let {
		summary,
		loading = false
	}: {
		summary?: FleetSummary | null;
		loading?: boolean;
	} = $props();

	const metrics = $derived.by(() => {
		if (!summary) return [];
		return [
			{
				label: 'Nodes',
				value: summary.total_nodes,
				sub: `${summary.online_nodes} online / ${summary.offline_nodes} offline`,
				tone: summary.offline_nodes > 0 ? 'warn' : 'default'
			},
			{
				label: 'Online Nodes',
				value: summary.online_nodes,
				sub: 'heartbeat < 30s',
				tone: summary.online_nodes > 0 ? 'ok' : 'muted'
			},
			{
				label: 'Instances',
				value: summary.total_instances,
				sub: `${summary.running_instances} running`,
				tone: 'default'
			},
			{
				label: 'Degraded / Failed',
				value: summary.degraded_instances,
				sub: summary.degraded_instances > 0 ? 'attention required' : 'none reported',
				tone: summary.degraded_instances > 0 ? 'error' : 'muted'
			}
		] as const;
	});
</script>

<div class="grid grid-cols-2 border border-border bg-card sm:grid-cols-4">
	{#if loading}
		{#each [0, 1, 2, 3] as idx (idx)}
			<div
				class="flex flex-col gap-1.5 border-b border-r border-border p-3 last:border-r-0 sm:border-b-0"
			>
				<Skeleton class="h-3 w-20" />
				<Skeleton class="h-6 w-12" />
				<Skeleton class="h-3 w-28" />
			</div>
		{/each}
	{:else}
		{#each metrics as item, idx (item.label)}
			<div
				class="flex flex-col gap-0.5 border-b border-r border-border p-3 sm:border-b-0 {idx === 3
					? 'border-r-0'
					: ''} {idx === 1 ? 'border-r-0 sm:border-r' : ''} {idx >= 2 ? 'border-b-0' : ''}"
			>
				<span class="text-[11px] font-medium text-muted-foreground">{item.label}</span>
				<span
					class="text-lg font-semibold leading-tight tracking-tight tabular-nums {item.tone ===
					'error'
						? 'text-destructive'
						: 'text-foreground'}"
				>
					{item.value}
				</span>
				<span class="text-[11px] text-muted-foreground tabular-nums">{item.sub}</span>
			</div>
		{/each}
	{/if}
</div>
