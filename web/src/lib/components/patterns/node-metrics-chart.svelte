<script lang="ts" module>
	export type MetricsRange = '1h' | '6h' | '24h' | '7d';

	export const METRICS_RANGES: ReadonlyArray<MetricsRange> = ['1h', '6h', '24h', '7d'];

	export function isMetricsRange(value: string): value is MetricsRange {
		return value === '1h' || value === '6h' || value === '24h' || value === '7d';
	}
</script>

<script lang="ts">
	import AlertCircleIcon from '@lucide/svelte/icons/alert-circle';
	import { LineChart } from 'layerchart';
	import { formatApiError } from '$lib/api/client';
	import type { NodeGpu, NodeMetricSample } from '$lib/api/generated/types.gen';
	import Alert from '$lib/components/app/alert.svelte';
	import Button from '$lib/components/app/button.svelte';
	import Skeleton from '$lib/components/app/skeleton.svelte';
	import {
		ChartContainer,
		ChartTooltip,
		type ChartConfig
	} from '$lib/components/ui/chart/index.js';
	import * as Tabs from '$lib/components/ui/tabs/index.js';
	import {
		clampPercent,
		formatPercent,
		formatRelativeTime,
		formatTimestamp,
		ratioPercent
	} from '$lib/format';
	import { getLocale, t } from '$lib/i18n';

	let {
		samples,
		hardwareGpus = [],
		range = $bindable<MetricsRange>('24h'),
		isPending = false,
		isError = false,
		error = null,
		dataUpdatedAt = 0,
		onRetry
	}: {
		samples: ReadonlyArray<NodeMetricSample>;
		hardwareGpus?: ReadonlyArray<NodeGpu>;
		range: MetricsRange;
		isPending?: boolean;
		isError?: boolean;
		error?: unknown;
		dataUpdatedAt?: number;
		onRetry?: () => void;
	} = $props();

	interface MetricChartRow {
		time: Date;
		cpu: number | null;
		memory: number | null;
		disk: number | null;
		gpu: number | null;
	}

	const formattedError = $derived(isError ? formatApiError(error) : null);

	const newestSampleAt = $derived(
		samples.length > 0 ? (samples[samples.length - 1]?.sampled_at ?? null) : null
	);
	const updatedIso = $derived(
		newestSampleAt ?? (dataUpdatedAt > 0 ? new Date(dataUpdatedAt).toISOString() : null)
	);

	const gpuSeriesInfo = $derived.by((): { index: number; label: string } | null => {
		let chosenIndex: number | null = null;
		for (const sample of samples) {
			for (const gpu of sample.gpus ?? []) {
				if (gpu.utilization_percent != null && Number.isFinite(gpu.utilization_percent)) {
					if (chosenIndex === null || gpu.index < chosenIndex) {
						chosenIndex = gpu.index;
					}
				}
			}
		}
		if (chosenIndex === null) return null;
		const hwMatch = hardwareGpus.find((g) => g.index === chosenIndex);
		const name = hwMatch?.name?.trim();
		return {
			index: chosenIndex,
			label: name ? `${t('nodes.metric.gpu')} · ${name}` : t('nodes.metric.gpu')
		};
	});

	const chartRows = $derived.by((): MetricChartRow[] => {
		const gpuIndex = gpuSeriesInfo?.index ?? null;
		const rows: MetricChartRow[] = [];
		for (const sample of samples) {
			const time = new Date(sample.sampled_at);
			if (Number.isNaN(time.getTime())) continue;
			const cpu = Number.isFinite(sample.cpu_percent)
				? clampPercent(sample.cpu_percent)
				: null;
			const memory = ratioPercent(sample.memory_used_bytes, sample.memory_total_bytes);
			const disk = ratioPercent(sample.disk_used_bytes, sample.disk_total_bytes);
			let gpu: number | null = null;
			if (gpuIndex !== null) {
				const gpuMetric = sample.gpus?.find((g) => g.index === gpuIndex);
				if (
					gpuMetric &&
					gpuMetric.utilization_percent != null &&
					Number.isFinite(gpuMetric.utilization_percent)
				) {
					gpu = clampPercent(gpuMetric.utilization_percent);
				}
			}
			rows.push({ time, cpu, memory, disk, gpu });
		}
		return rows;
	});

	const xDomain = $derived.by((): [Date, Date] | undefined => {
		if (chartRows.length === 0) return undefined;
		const first = chartRows[0].time.getTime();
		const last = chartRows[chartRows.length - 1].time.getTime();
		if (first === last) {
			return [new Date(first - 60_000), new Date(first + 60_000)];
		}
		return undefined;
	});

	const chartSeries = $derived.by(() => {
		const list: Array<{
			key: 'cpu' | 'memory' | 'disk' | 'gpu';
			label: string;
			color: string;
		}> = [
			{ key: 'cpu', label: t('nodes.metric.cpu'), color: 'var(--chart-1)' },
			{ key: 'memory', label: t('nodes.metric.memory'), color: 'var(--chart-2)' },
			{ key: 'disk', label: t('nodes.metric.disk'), color: 'var(--chart-3)' }
		];
		if (gpuSeriesInfo) {
			list.push({
				key: 'gpu',
				label: gpuSeriesInfo.label,
				color: 'var(--chart-4)'
			});
		}
		return list;
	});

	const chartConfig = $derived.by((): ChartConfig => {
		const cfg: ChartConfig = {};
		for (const item of chartSeries) {
			cfg[item.key] = { label: item.label, color: item.color };
		}
		return cfg;
	});

	function handleRangeChange(next: string) {
		if (isMetricsRange(next)) {
			range = next;
		}
	}

	const SHORT_SPAN_MS = 10 * 60_000;

	const includeAxisSeconds = $derived.by((): boolean => {
		if (chartRows.length === 0) return false;
		let minTime = Infinity;
		let maxTime = -Infinity;
		for (const row of chartRows) {
			const time = row.time.getTime();
			if (time < minTime) minTime = time;
			if (time > maxTime) maxTime = time;
		}
		return maxTime - minTime < SHORT_SPAN_MS;
	});

	function formatAxisTick(value: unknown): string {
		const date = value instanceof Date ? value : new Date(String(value));
		if (Number.isNaN(date.getTime())) return '';
		const loc = getLocale();
		try {
			if (includeAxisSeconds) {
				return new Intl.DateTimeFormat(loc, {
					hour: '2-digit',
					minute: '2-digit',
					second: '2-digit',
					hour12: false
				}).format(date);
			}
			if (range === '7d') {
				return new Intl.DateTimeFormat(loc, {
					month: 'short',
					day: 'numeric'
				}).format(date);
			}
			return new Intl.DateTimeFormat(loc, {
				hour: '2-digit',
				minute: '2-digit',
				hour12: false
			}).format(date);
		} catch {
			return includeAxisSeconds
				? date.toISOString().slice(11, 19)
				: date.toISOString().slice(11, 16);
		}
	}

	function formatTooltipTime(value: unknown): string {
		if (value instanceof Date && !Number.isNaN(value.getTime())) {
			return formatTimestamp(value.toISOString());
		}
		if (typeof value === 'string' || typeof value === 'number') {
			const parsed = new Date(value);
			if (!Number.isNaN(parsed.getTime())) {
				return formatTimestamp(parsed.toISOString());
			}
		}
		return String(value ?? '');
	}

	function formatYAxisTick(value: unknown): string {
		return `${value}%`;
	}
</script>

<section class="flex min-w-0 flex-col gap-2.5">
	<div class="flex flex-wrap items-center justify-between gap-2">
		<div class="flex min-w-0 flex-wrap items-baseline gap-2.5">
			<h2 class="text-sm font-medium text-foreground">
				{t('nodeDetail.timeline.heading')}
			</h2>
			{#if updatedIso}
				<span
					class="text-xs text-muted-foreground tabular-nums"
					title={formatTimestamp(updatedIso)}
				>
					{t('nodeDetail.timeline.updated', { relative: formatRelativeTime(updatedIso) })}
				</span>
			{/if}
		</div>

		<Tabs.Root value={range} onValueChange={handleRangeChange}>
			<Tabs.List
				aria-label={t('nodeDetail.timeline.rangeAria')}
				class="h-7 rounded-none border border-border bg-muted p-0.5"
			>
				{#each METRICS_RANGES as opt (opt)}
					<Tabs.Trigger
						value={opt}
						class="h-full rounded-none px-2.5 text-xs font-medium tabular-nums shadow-none"
					>
						{opt}
					</Tabs.Trigger>
				{/each}
			</Tabs.List>
		</Tabs.Root>
	</div>

	<div class="min-w-0 border border-border bg-card p-4">
		{#if isPending && chartRows.length === 0}
			<Skeleton class="h-[260px] w-full" />
		{:else if isError && formattedError}
			<Alert
				variant="destructive"
				title={formattedError.code
					? t('nodeDetail.timeline.loadErrorTitleWithCode', { code: formattedError.code })
					: t('nodeDetail.timeline.loadErrorTitle')}
				description={formattedError.message}
			>
				{#snippet icon()}
					<AlertCircleIcon />
				{/snippet}
				{#if formattedError.details}
					<p class="mt-1 break-all font-mono text-[11px]">{formattedError.details}</p>
				{/if}
				{#snippet action()}
					{#if onRetry}
						<Button variant="outline" size="sm" onclick={onRetry}>
							{t('common.retry')}
						</Button>
					{/if}
				{/snippet}
			</Alert>
		{:else if chartRows.length === 0}
			<div
				class="flex h-[220px] items-center justify-center border border-dashed border-border bg-muted/25 px-4 text-center"
			>
				<p class="max-w-md text-xs text-muted-foreground">
					{t('nodeDetail.timeline.empty')}
				</p>
			</div>
		{:else}
			<div class="flex min-w-0 flex-col gap-3">
				<div class="flex flex-wrap items-center gap-x-4 gap-y-1.5 text-xs">
					{#each chartSeries as series (series.key)}
						<span class="inline-flex min-w-0 items-center gap-1.5 text-muted-foreground">
							<span
								aria-hidden="true"
								class="size-2.5 shrink-0"
								style="background-color: {series.color};"
							></span>
							<span class="truncate">{series.label}</span>
						</span>
					{/each}
				</div>

				<div class="min-w-0 overflow-hidden">
					<ChartContainer
						config={chartConfig}
						class="aspect-auto h-[260px] w-full [&_.lc-grid-y-rule]:stroke-border [&_.lc-root-container]:h-full"
					>
						<LineChart
							data={chartRows}
							x="time"
							{xDomain}
							yDomain={[0, 100]}
							yNice={false}
							seriesLayout="overlap"
							series={chartSeries}
							points={chartRows.length === 1 ? { r: 4 } : false}
							grid={true}
							rule={false}
							padding={{ top: 10, right: 24, bottom: 32, left: 44 }}
							props={{
								grid: {
									yTicks: [0, 25, 50, 75, 100]
								},
								yAxis: {
									ticks: [25, 50, 75, 100],
									format: formatYAxisTick,
									tickLabelProps: {
										dx: -6
									}
								},
								xAxis: {
									format: formatAxisTick,
									tickOcclusion: { padding: 12 },
									tickLabelProps: {
										dy: 10
									}
								},
								spline: {
									class: 'stroke-[1.75]'
								}
							}}
						>
							{#snippet tooltip()}
								<ChartTooltip
									class="rounded-none border-border bg-popover text-popover-foreground shadow-none"
									labelFormatter={formatTooltipTime}
								>
									{#snippet formatter({ value, name, item })}
										{@const numeric =
											typeof value === 'number' && Number.isFinite(value)
												? value
												: null}
										{@const swatchColor = item.config?.color ?? item.color}
										<div class="flex flex-1 items-center justify-between gap-4 leading-none">
											<span class="inline-flex items-center gap-1.5 text-muted-foreground">
												<span
													aria-hidden="true"
													class="size-2 shrink-0"
													style="background-color: {swatchColor};"
												></span>
												<span>{name}</span>
											</span>
											<span class="font-mono font-medium text-foreground tabular-nums">
												{numeric !== null ? formatPercent(numeric) : '—'}
											</span>
										</div>
									{/snippet}
								</ChartTooltip>
							{/snippet}
						</LineChart>
					</ChartContainer>
				</div>

				{#if chartRows.length === 1 || !gpuSeriesInfo}
					<div class="flex flex-col gap-1 text-xs text-muted-foreground">
						{#if chartRows.length === 1}
							<p>{t('nodeDetail.timeline.singlePointNote')}</p>
						{/if}
						{#if !gpuSeriesInfo}
							<p>{t('nodeDetail.timeline.gpuUnavailableNote')}</p>
						{/if}
					</div>
				{/if}
			</div>
		{/if}
	</div>
</section>
