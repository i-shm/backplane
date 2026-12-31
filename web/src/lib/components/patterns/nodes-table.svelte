<!-- Fleet nodes grid: compact clickable node cards with hardware summary and current usage bars. -->
<script lang="ts">
	import ServerOffIcon from '@lucide/svelte/icons/server-off';
	import type { NodeSummary } from '$lib/api/generated/types.gen';
	import EmptyState from '$lib/components/app/empty-state.svelte';
	import StatusBadge from '$lib/components/app/status-badge.svelte';
	import {
		clampPercent,
		formatBytes,
		formatNumber,
		formatOsFamily,
		formatPercent,
		formatRelativeTime,
		formatTimestamp,
		ratioPercent
	} from '$lib/format';
	import { t } from '$lib/i18n';

	let { nodes }: { nodes: NodeSummary[] } = $props();

	function formatOsLine(node: NodeSummary): string {
		const pretty = node.hardware?.os_pretty_name?.trim();
		if (pretty) return pretty;
		if (node.platform) {
			return `${formatOsFamily(node.platform.os)} (${node.platform.arch})`;
		}
		return '—';
	}

	function formatCpuMemoryLine(node: NodeSummary): string {
		const model = node.hardware?.cpu_model?.trim();
		const cores =
			node.hardware?.physical_cores != null
				? t('nodes.cpuCores', {
						physical: formatNumber(node.hardware.physical_cores),
						logical: formatNumber(node.cpu_count)
					})
				: t('nodes.cpuLogical', {
						logical: formatNumber(node.cpu_count)
					});
		const mem = formatBytes(node.memory_total_bytes);
		return model ? `${model} · ${cores} · ${mem}` : `${cores} · ${mem}`;
	}

	function formatGpuLine(node: NodeSummary): string {
		const gpus = node.hardware?.gpus ?? [];
		if (gpus.length === 0) return t('nodes.noGpu');
		return gpus.map((gpu) => gpu.name).join(', ');
	}

	function getNodeUsage(node: NodeSummary): {
		cpu: number | null;
		memory: number | null;
		disk: number | null;
		gpu: number | null;
	} {
		const metrics = node.latest_metrics;
		if (!metrics) {
			return { cpu: null, memory: null, disk: null, gpu: null };
		}
		const cpu = Number.isFinite(metrics.cpu_percent) ? clampPercent(metrics.cpu_percent) : null;
		const memory = ratioPercent(metrics.memory_used_bytes, metrics.memory_total_bytes);
		const disk = ratioPercent(metrics.disk_used_bytes, metrics.disk_total_bytes);
		const firstGpu = (metrics.gpus ?? []).find(
			(g) => g.utilization_percent != null && Number.isFinite(g.utilization_percent)
		);
		const gpu =
			firstGpu && firstGpu.utilization_percent != null
				? clampPercent(firstGpu.utilization_percent)
				: null;
		return { cpu, memory, disk, gpu };
	}
</script>

<section class="flex min-w-0 flex-col gap-2.5">
	<div class="flex items-baseline gap-2">
		<h2 class="text-sm font-medium text-foreground">{t('nodes.heading')}</h2>
		<span class="text-xs text-muted-foreground tabular-nums">{formatNumber(nodes.length)}</span>
	</div>

	{#if nodes.length === 0}
		<EmptyState title={t('nodes.empty.title')} description={t('nodes.empty.description')}>
			{#snippet icon()}
				<ServerOffIcon />
			{/snippet}
		</EmptyState>
	{:else}
		<div class="grid gap-3 sm:grid-cols-2">
			{#each nodes as node (node.id)}
				{@const usage = getNodeUsage(node)}
				{@const meters = [
					{ key: 'cpu', label: t('nodes.metric.cpu'), value: usage.cpu, color: 'var(--chart-1)' },
					{
						key: 'memory',
						label: t('nodes.metric.memory'),
						value: usage.memory,
						color: 'var(--chart-2)'
					},
					{
						key: 'disk',
						label: t('nodes.metric.disk'),
						value: usage.disk,
						color: 'var(--chart-3)'
					},
					{ key: 'gpu', label: t('nodes.metric.gpu'), value: usage.gpu, color: 'var(--chart-4)' }
				]}
				<a
					href={`/nodes/${encodeURIComponent(node.id)}`}
					class="bp-transition flex min-w-0 flex-col gap-3 border border-border bg-card p-4 text-left outline-none hover:border-foreground/30 focus-visible:ring-2 focus-visible:ring-ring"
				>
					<div class="flex min-w-0 items-center justify-between gap-2">
						<div class="flex min-w-0 items-center gap-2">
							<span class="truncate text-sm font-medium text-foreground">{node.name}</span>
							<StatusBadge kind="node" value={node.status} />
						</div>
						<span
							class="shrink-0 text-xs text-muted-foreground tabular-nums"
							title={formatTimestamp(node.last_seen_at)}
						>
							{formatRelativeTime(node.last_seen_at)}
						</span>
					</div>

					<div class="flex min-w-0 flex-col gap-0.5 text-xs text-muted-foreground">
						<p class="truncate" title={formatOsLine(node)}>{formatOsLine(node)}</p>
						<p class="truncate tabular-nums" title={formatCpuMemoryLine(node)}>
							{formatCpuMemoryLine(node)}
						</p>
						<p class="truncate" title={formatGpuLine(node)}>{formatGpuLine(node)}</p>
					</div>

					<div class="grid grid-cols-4 gap-2.5 border-t border-border pt-3">
						{#each meters as meter (meter.key)}
							<div class="flex min-w-0 flex-col gap-1">
								<div class="flex items-baseline justify-between gap-1">
									<span class="truncate text-[11px] text-muted-foreground">{meter.label}</span>
									<span class="shrink-0 text-xs font-medium text-foreground tabular-nums">
										{formatPercent(meter.value, { maximumFractionDigits: 0 })}
									</span>
								</div>
								<div class="h-[3px] w-full overflow-hidden bg-muted">
									{#if meter.value !== null}
										<div
											class="h-full"
											style="width: {meter.value}%; background-color: {meter.color};"
										></div>
									{/if}
								</div>
							</div>
						{/each}
					</div>
				</a>
			{/each}
		</div>
	{/if}
</section>
