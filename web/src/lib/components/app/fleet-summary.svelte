<!-- Signal Backplane System Bus Header: replaces generic KPI cards with a hardware bus telemetry strip. -->
<script lang="ts">
	import type { FleetSummary, InstanceSummary } from '$lib/api/generated/types.gen';
	import Skeleton from '$lib/components/app/skeleton.svelte';
	import StatusLed from '$lib/components/app/status-led.svelte';
	import { formatNumber, formatRelativeTime, formatTimestamp } from '$lib/format';
	import { t } from '$lib/i18n';
	import type { Snippet } from 'svelte';

	let {
		summary,
		instances = [],
		driftedCount = 0,
		generatedAt = null,
		loading = false,
		actions
	}: {
		summary?: FleetSummary | null;
		instances?: ReadonlyArray<InstanceSummary>;
		driftedCount?: number;
		generatedAt?: string | null;
		loading?: boolean;
		actions?: Snippet;
	} = $props();

	const telemetry = $derived.by(() => {
		if (!summary) return null;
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
		const attentionTotal = summary.degraded_instances + summary.offline_nodes + driftedCount;

		return {
			managedCount,
			discoveredCount,
			stoppedCount,
			otherCount,
			attentionTotal
		};
	});

	const busTone = $derived.by(() => {
		if (!summary || !telemetry) return 'muted' as const;
		if (summary.degraded_instances > 0 || summary.offline_nodes > 0) return 'error' as const;
		if (driftedCount > 0) return 'warn' as const;
		return 'ok' as const;
	});
</script>

<section class="min-w-0 border border-border bg-card">
	<!-- Top hardware scale & bus header rail -->
	<div
		class="flex flex-wrap items-center justify-between gap-2 border-b border-border bg-background/70 px-3 py-2"
	>
		<div class="flex min-w-0 flex-wrap items-center gap-2">
			<StatusLed tone={busTone} pulse={busTone !== 'muted'} size="sm" />
			<span class="font-mono text-[10px] font-semibold uppercase tracking-[0.1em] text-foreground">
				{t('bus.kicker')}
			</span>
			{#if generatedAt}
				<span
					class="hidden font-mono text-[10px] text-muted-foreground tabular-nums sm:inline"
					title={formatTimestamp(generatedAt)}
				>
					// {t('fleet.snapshotAt', {
						relative: formatRelativeTime(generatedAt),
						timestamp: formatTimestamp(generatedAt)
					})}
				</span>
			{:else if loading}
				<span class="font-mono text-[10px] text-muted-foreground">
					// {t('fleet.loadingSnapshot')}
				</span>
			{/if}
		</div>

		<div class="flex shrink-0 items-center gap-2">
			<!-- Precision bus ruler tick marks (desktop visual scale) -->
			<div aria-hidden="true" class="hidden items-end gap-1 pr-1 lg:flex">
				{#each [0, 1, 2, 3, 4, 5, 6, 7, 8] as tick (tick)}
					<span
						class="w-px {tick % 4 === 0 ? 'h-3 bg-[var(--bp-border-strong)]' : 'h-1.5 bg-border'}"
					></span>
				{/each}
			</div>
			{#if actions}
				{@render actions()}
			{/if}
		</div>
	</div>

	<!-- Primary three-bay System Bus readout -->
	<div class="grid grid-cols-1 divide-y divide-border sm:grid-cols-3 sm:divide-x sm:divide-y-0">
		{#if loading}
			{#each [0, 1, 2] as idx (idx)}
				<div class="flex flex-col gap-2 p-3.5">
					<Skeleton class="h-3 w-24" />
					<Skeleton class="h-8 w-28" />
					<Skeleton class="h-3 w-40" />
				</div>
			{/each}
		{:else if summary && telemetry}
			<!-- Bay 1: Nodes online / total -->
			<div class="flex min-w-0 flex-col justify-between gap-1.5 p-3.5">
				<div class="flex items-center justify-between gap-2">
					<span class="bp-kicker">{t('bus.nodesHeading')}</span>
					<StatusLed
						tone={summary.offline_nodes > 0 ? 'warn' : summary.online_nodes > 0 ? 'ok' : 'muted'}
						pulse={summary.online_nodes > 0}
						size="xs"
					/>
				</div>
				<div class="flex items-baseline gap-1.5 font-mono tabular-nums">
					<span
						class="text-2xl font-semibold leading-none tracking-tight {summary.online_nodes > 0
							? 'bp-signal-text'
							: 'text-foreground'}"
					>
						{formatNumber(summary.online_nodes)}
					</span>
					<span class="text-sm text-muted-foreground">/ {formatNumber(summary.total_nodes)}</span>
				</div>
				<span class="truncate font-mono text-[11px] text-muted-foreground tabular-nums">
					{t('summary.nodes.sub', {
						online: formatNumber(summary.online_nodes),
						offline: formatNumber(summary.offline_nodes)
					})}
				</span>
			</div>

			<!-- Bay 2: Instances running / total -->
			<div class="flex min-w-0 flex-col justify-between gap-1.5 p-3.5">
				<div class="flex items-center justify-between gap-2">
					<span class="bp-kicker">{t('bus.instancesHeading')}</span>
					<StatusLed
						tone={summary.running_instances > 0 ? 'ok' : 'muted'}
						pulse={summary.running_instances > 0}
						size="xs"
					/>
				</div>
				<div class="flex items-baseline gap-1.5 font-mono tabular-nums">
					<span class="text-2xl font-semibold leading-none tracking-tight text-foreground">
						{formatNumber(summary.running_instances)}
					</span>
					<span class="text-sm text-muted-foreground">
						/ {formatNumber(summary.total_instances)}
					</span>
				</div>
				<span class="truncate font-mono text-[11px] text-muted-foreground tabular-nums">
					{t('summary.instances.sub', {
						managed: formatNumber(telemetry.managedCount),
						discovered: formatNumber(telemetry.discoveredCount)
					})}
					·
					{telemetry.otherCount > 0
						? t('summary.runState.subWithOther', {
								running: formatNumber(summary.running_instances),
								stopped: formatNumber(telemetry.stoppedCount),
								other: formatNumber(telemetry.otherCount)
							})
						: t('summary.runState.sub', {
								running: formatNumber(summary.running_instances),
								stopped: formatNumber(telemetry.stoppedCount)
							})}
				</span>
			</div>

			<!-- Bay 3: Attention count -->
			<div
				class="flex min-w-0 flex-col justify-between gap-1.5 p-3.5 {telemetry.attentionTotal > 0
					? summary.degraded_instances > 0 || summary.offline_nodes > 0
						? 'bg-destructive/5'
						: 'bg-[var(--bp-warn-dim)]'
					: ''}"
			>
				<div class="flex items-center justify-between gap-2">
					<span class="bp-kicker">{t('bus.attentionHeading')}</span>
					<StatusLed
						tone={telemetry.attentionTotal === 0
							? 'ok'
							: summary.degraded_instances > 0 || summary.offline_nodes > 0
								? 'error'
								: 'warn'}
						pulse={telemetry.attentionTotal > 0}
						size="xs"
					/>
				</div>
				<div class="flex items-baseline gap-2 font-mono tabular-nums">
					<span
						class="text-2xl font-semibold leading-none tracking-tight {telemetry.attentionTotal ===
						0
							? 'bp-signal-text'
							: summary.degraded_instances > 0 || summary.offline_nodes > 0
								? 'bp-danger-text'
								: 'bp-warn-text'}"
					>
						{formatNumber(telemetry.attentionTotal)}
					</span>
					<span class="font-mono text-[10px] uppercase tracking-[0.06em] text-muted-foreground">
						{telemetry.attentionTotal === 0
							? t('bus.attentionClear')
							: t('summary.degraded.attention')}
					</span>
				</div>
				<span class="truncate font-mono text-[11px] text-muted-foreground tabular-nums">
					{t('bus.attentionBreakdown', {
						faults: formatNumber(summary.degraded_instances),
						offline: formatNumber(summary.offline_nodes),
						drift: formatNumber(driftedCount)
					})}
				</span>
			</div>
		{/if}
	</div>
</section>
