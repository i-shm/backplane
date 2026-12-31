<script lang="ts">
	import { page } from '$app/state';
	import { createQuery } from '@tanstack/svelte-query';
	import AlertCircleIcon from '@lucide/svelte/icons/alert-circle';
	import ArrowLeftIcon from '@lucide/svelte/icons/arrow-left';
	import RefreshCwIcon from '@lucide/svelte/icons/refresh-cw';
	import SearchXIcon from '@lucide/svelte/icons/search-x';
	import { formatApiError } from '$lib/api/client';
	import {
		getFleetOptions,
		getNodeMetricsOptions
	} from '$lib/api/generated/@tanstack/svelte-query.gen';
	import Alert from '$lib/components/app/alert.svelte';
	import Button from '$lib/components/app/button.svelte';
	import EmptyState from '$lib/components/app/empty-state.svelte';
	import Skeleton from '$lib/components/app/skeleton.svelte';
	import Spinner from '$lib/components/app/spinner.svelte';
	import StatusBadge from '$lib/components/app/status-badge.svelte';
	import NodeMetricsChart, {
		type MetricsRange
	} from '$lib/components/patterns/node-metrics-chart.svelte';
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

	const nodeId = $derived.by(() => {
		const raw = page.params.id ?? '';
		try {
			return decodeURIComponent(raw);
		} catch {
			return raw;
		}
	});

	let range = $state<MetricsRange>('24h');

	const fleetQuery = createQuery(() => ({
		...getFleetOptions(),
		refetchInterval: 30_000
	}));

	const metricsQuery = createQuery(() => ({
		...getNodeMetricsOptions({
			path: { id: nodeId },
			query: { range }
		}),
		enabled: nodeId.length > 0,
		refetchInterval: 60_000
	}));

	const formattedFleetError = $derived(
		fleetQuery.isError ? formatApiError(fleetQuery.error) : null
	);

	const node = $derived(
		fleetQuery.data?.nodes.find((item) => item.id === nodeId) ?? null
	);

	const isRefreshing = $derived(fleetQuery.isFetching || metricsQuery.isFetching);

	function refreshAll() {
		void fleetQuery.refetch();
		void metricsQuery.refetch();
	}

	const latest = $derived(node?.latest_metrics ?? null);
	const hardware = $derived(node?.hardware ?? null);
	const hardwareGpus = $derived(hardware?.gpus ?? []);
	const hardwareDisks = $derived(hardware?.disks ?? []);

	const cpuPercent = $derived(
		latest && Number.isFinite(latest.cpu_percent) ? clampPercent(latest.cpu_percent) : null
	);
	const memoryPercent = $derived(
		latest ? ratioPercent(latest.memory_used_bytes, latest.memory_total_bytes) : null
	);
	const diskPercent = $derived(
		latest ? ratioPercent(latest.disk_used_bytes, latest.disk_total_bytes) : null
	);

	const firstGpuMetric = $derived(
		(latest?.gpus ?? []).find(
			(g) => g.utilization_percent != null && Number.isFinite(g.utilization_percent)
		) ?? null
	);
	const gpuPercent = $derived(
		firstGpuMetric && firstGpuMetric.utilization_percent != null
			? clampPercent(firstGpuMetric.utilization_percent)
			: null
	);

	const gpuSecondary = $derived.by(() => {
		if (firstGpuMetric) {
			const parts: string[] = [];
			if (
				firstGpuMetric.memory_used_bytes != null &&
				firstGpuMetric.memory_total_bytes != null
			) {
				parts.push(
					`${formatBytes(firstGpuMetric.memory_used_bytes)} / ${formatBytes(firstGpuMetric.memory_total_bytes)}`
				);
			} else {
				const hwName = hardwareGpus.find((g) => g.index === firstGpuMetric.index)?.name;
				if (hwName) parts.push(hwName);
			}
			if (firstGpuMetric.temperature_c != null && Number.isFinite(firstGpuMetric.temperature_c)) {
				parts.push(`${formatNumber(firstGpuMetric.temperature_c, { maximumFractionDigits: 0 })}°C`);
			}
			return parts.join(' · ') || '—';
		}
		if (hardwareGpus.length > 0) {
			return t('nodeDetail.usage.gpuUnavailable');
		}
		return t('nodeDetail.usage.noGpuDetected');
	});

	const osPrettyName = $derived.by(() => {
		if (!node) return '—';
		const pretty = hardware?.os_pretty_name?.trim();
		if (pretty) return pretty;
		if (node.platform) return formatOsFamily(node.platform.os);
		return '—';
	});

	const podmanVersion = $derived(
		node ? (node.platform?.runtime_version ?? node.podman_version ?? '—') : '—'
	);

	const cpuCoresLabel = $derived.by(() => {
		if (!node) return '—';
		if (hardware?.physical_cores != null) {
			return t('nodeDetail.config.cpuCoresBoth', {
				physical: formatNumber(hardware.physical_cores),
				logical: formatNumber(node.cpu_count)
			});
		}
		return t('nodeDetail.config.cpuCoresLogicalOnly', {
			logical: formatNumber(node.cpu_count)
		});
	});
</script>

<svelte:head>
	<title>
		{node
			? t('title.nodeDetail', { name: node.name })
			: t('title.nodeDetailFallback')}
	</title>
</svelte:head>

<div class="flex min-w-0 flex-col gap-6">
	{#if fleetQuery.isPending && !fleetQuery.data}
		<div class="flex flex-col gap-3">
			<Skeleton class="h-4 w-20" />
			<Skeleton class="h-8 w-56" />
			<div class="grid grid-cols-2 gap-3 lg:grid-cols-4">
				<Skeleton class="h-24 w-full" />
				<Skeleton class="h-24 w-full" />
				<Skeleton class="h-24 w-full" />
				<Skeleton class="h-24 w-full" />
			</div>
			<Skeleton class="h-56 w-full" />
			<Skeleton class="h-72 w-full" />
		</div>
	{:else if fleetQuery.isError && formattedFleetError}
		<Alert
			variant="destructive"
			title={formattedFleetError.code
				? t('fleet.loadErrorTitleWithCode', { code: formattedFleetError.code })
				: t('fleet.loadErrorTitle')}
			description={formattedFleetError.message}
		>
			{#snippet icon()}
				<AlertCircleIcon />
			{/snippet}
			{#if formattedFleetError.details}
				<p class="mt-1 break-all font-mono text-[11px]">{formattedFleetError.details}</p>
			{/if}
			{#snippet action()}
				<Button variant="outline" size="sm" onclick={() => fleetQuery.refetch()}>
					{t('common.retry')}
				</Button>
			{/snippet}
		</Alert>
	{:else if !node}
		<EmptyState
			title={t('nodeDetail.notFound.title')}
			description={t('nodeDetail.notFound.description', { id: nodeId })}
		>
			{#snippet icon()}
				<SearchXIcon />
			{/snippet}
			{#snippet actions()}
				<Button variant="outline" size="default" href="/">
					<ArrowLeftIcon class="size-3.5" />
					<span>{t('nodeDetail.backToNodes')}</span>
				</Button>
			{/snippet}
		</EmptyState>
	{:else}
		<!-- Header -->
		<div class="flex flex-col gap-2">
			<div>
				<a
					href="/"
					class="bp-transition inline-flex items-center gap-1.5 text-xs text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
				>
					<ArrowLeftIcon class="size-3.5" />
					<span>{t('nodeDetail.backToNodes')}</span>
				</a>
			</div>

			<div class="flex flex-wrap items-start justify-between gap-3">
				<div class="flex min-w-0 flex-col gap-1">
					<div class="flex min-w-0 flex-wrap items-center gap-2.5">
						<h1 class="truncate text-2xl font-semibold tracking-tight text-foreground">
							{node.name}
						</h1>
						<StatusBadge kind="node" value={node.status} />
					</div>
					<p
						class="text-xs text-muted-foreground tabular-nums"
						title={formatTimestamp(node.last_seen_at)}
					>
						{t('nodeDetail.lastSeen', { relative: formatRelativeTime(node.last_seen_at) })}
					</p>
				</div>

				<Button
					variant="outline"
					size="default"
					disabled={isRefreshing}
					onclick={refreshAll}
				>
					{#if isRefreshing}
						<Spinner class="size-3.5" />
					{:else}
						<RefreshCwIcon class="size-3.5" />
					{/if}
					<span>{t('common.refresh')}</span>
				</Button>
			</div>
		</div>

		<!-- Current usage -->
		<section class="flex min-w-0 flex-col gap-2.5">
			<div class="flex flex-wrap items-baseline justify-between gap-2">
				<h2 class="text-sm font-medium text-foreground">{t('nodeDetail.usage.heading')}</h2>
				{#if node.status === 'offline'}
					<span
						class="text-xs text-muted-foreground tabular-nums"
						title={formatTimestamp(latest?.sampled_at ?? node.last_seen_at)}
					>
						{#if latest}
							{t('nodeDetail.usage.offlineSample', {
								relative: formatRelativeTime(latest.sampled_at)
							})}
						{:else}
							{t('nodeDetail.usage.offlineSeen', {
								relative: formatRelativeTime(node.last_seen_at)
							})}
						{/if}
					</span>
				{/if}
			</div>

			<div class="grid grid-cols-2 gap-3 lg:grid-cols-4">
				<!-- CPU Tile -->
				<div class="flex min-w-0 flex-col gap-2 border border-border bg-card p-4">
					<span class="text-xs text-muted-foreground">{t('nodes.metric.cpu')}</span>
					<span class="text-2xl font-semibold tracking-tight text-foreground tabular-nums">
						{formatPercent(cpuPercent)}
					</span>
					<div class="h-[3px] w-full overflow-hidden bg-muted">
						{#if cpuPercent !== null}
							<div
								class="h-full"
								style="width: {cpuPercent}%; background-color: var(--chart-1);"
							></div>
						{/if}
					</div>
					<span class="truncate text-xs text-muted-foreground tabular-nums">
						{#if latest && Number.isFinite(latest.load1)}
							{t('nodeDetail.usage.load1', {
								value: formatNumber(latest.load1, {
									minimumFractionDigits: 2,
									maximumFractionDigits: 2
								})
							})}
						{:else}
							{t('nodeDetail.usage.noSample')}
						{/if}
					</span>
				</div>

				<!-- Memory Tile -->
				<div class="flex min-w-0 flex-col gap-2 border border-border bg-card p-4">
					<span class="text-xs text-muted-foreground">{t('nodes.metric.memory')}</span>
					<span class="text-2xl font-semibold tracking-tight text-foreground tabular-nums">
						{formatPercent(memoryPercent)}
					</span>
					<div class="h-[3px] w-full overflow-hidden bg-muted">
						{#if memoryPercent !== null}
							<div
								class="h-full"
								style="width: {memoryPercent}%; background-color: var(--chart-2);"
							></div>
						{/if}
					</div>
					<span class="truncate text-xs text-muted-foreground tabular-nums">
						{#if latest}
							{formatBytes(latest.memory_used_bytes)} / {formatBytes(latest.memory_total_bytes)}
						{:else}
							— / {formatBytes(node.memory_total_bytes)}
						{/if}
					</span>
				</div>

				<!-- Disk Tile -->
				<div class="flex min-w-0 flex-col gap-2 border border-border bg-card p-4">
					<span class="text-xs text-muted-foreground">{t('nodes.metric.disk')}</span>
					<span class="text-2xl font-semibold tracking-tight text-foreground tabular-nums">
						{formatPercent(diskPercent)}
					</span>
					<div class="h-[3px] w-full overflow-hidden bg-muted">
						{#if diskPercent !== null}
							<div
								class="h-full"
								style="width: {diskPercent}%; background-color: var(--chart-3);"
							></div>
						{/if}
					</div>
					<span class="truncate text-xs text-muted-foreground tabular-nums">
						{#if latest && latest.disk_total_bytes > 0}
							{formatBytes(latest.disk_used_bytes)} / {formatBytes(latest.disk_total_bytes)}
						{:else}
							—
						{/if}
					</span>
				</div>

				<!-- GPU Tile -->
				<div class="flex min-w-0 flex-col gap-2 border border-border bg-card p-4">
					<span class="text-xs text-muted-foreground">{t('nodes.metric.gpu')}</span>
					{#if gpuPercent !== null}
						<span class="text-2xl font-semibold tracking-tight text-foreground tabular-nums">
							{formatPercent(gpuPercent)}
						</span>
					{:else if hardwareGpus.length > 0}
						<span class="text-2xl font-semibold tracking-tight text-foreground tabular-nums">
							—
						</span>
					{:else}
						<span class="text-xl font-medium tracking-tight text-muted-foreground">
							{t('nodes.noGpu')}
						</span>
					{/if}
					<div class="h-[3px] w-full overflow-hidden bg-muted">
						{#if gpuPercent !== null}
							<div
								class="h-full"
								style="width: {gpuPercent}%; background-color: var(--chart-4);"
							></div>
						{/if}
					</div>
					<span class="truncate text-xs text-muted-foreground tabular-nums" title={gpuSecondary}>
						{gpuSecondary}
					</span>
				</div>
			</div>
		</section>

		<!-- Configuration -->
		<section class="flex min-w-0 flex-col gap-2.5">
			<h2 class="text-sm font-medium text-foreground">{t('nodeDetail.config.heading')}</h2>

			<div class="grid grid-cols-1 gap-px border border-border bg-border md:grid-cols-2">
				<!-- System -->
				<div class="flex min-w-0 flex-col gap-3 bg-card p-4">
					<h3 class="text-xs font-medium text-foreground">{t('nodeDetail.config.system')}</h3>
					<dl class="grid grid-cols-[minmax(6rem,auto)_1fr] gap-x-4 gap-y-2 text-xs">
						<dt class="text-muted-foreground">{t('nodeDetail.config.os')}</dt>
						<dd class="min-w-0 break-words text-foreground">{osPrettyName}</dd>

						<dt class="text-muted-foreground">{t('nodeDetail.config.kernel')}</dt>
						<dd class="min-w-0 break-all font-mono text-foreground">
							{hardware?.kernel_version?.trim() || '—'}
						</dd>

						<dt class="text-muted-foreground">{t('nodeDetail.config.arch')}</dt>
						<dd class="min-w-0 font-mono text-foreground">
							{node.platform?.arch || '—'}
						</dd>

						<dt class="text-muted-foreground">{t('nodeDetail.config.podman')}</dt>
						<dd class="min-w-0 font-mono text-foreground">{podmanVersion}</dd>

						<dt class="text-muted-foreground">{t('nodeDetail.config.agent')}</dt>
						<dd class="min-w-0 font-mono text-foreground">{node.agent_version || '—'}</dd>
					</dl>
				</div>

				<!-- CPU & Memory -->
				<div class="flex min-w-0 flex-col divide-y divide-border bg-card">
					<div class="flex min-w-0 flex-col gap-3 p-4">
						<h3 class="text-xs font-medium text-foreground">{t('nodeDetail.config.cpu')}</h3>
						<dl class="grid grid-cols-[minmax(6rem,auto)_1fr] gap-x-4 gap-y-2 text-xs">
							<dt class="text-muted-foreground">{t('nodeDetail.config.cpuModel')}</dt>
							<dd class="min-w-0 break-words text-foreground">
								{hardware?.cpu_model?.trim() || '—'}
							</dd>

							<dt class="text-muted-foreground">{t('nodeDetail.config.cpuCores')}</dt>
							<dd class="min-w-0 text-foreground tabular-nums">{cpuCoresLabel}</dd>
						</dl>
					</div>

					<div class="flex min-w-0 flex-col gap-3 p-4">
						<h3 class="text-xs font-medium text-foreground">
							{t('nodeDetail.config.memory')}
						</h3>
						<dl class="grid grid-cols-[minmax(6rem,auto)_1fr] gap-x-4 gap-y-2 text-xs">
							<dt class="text-muted-foreground">{t('nodeDetail.config.memoryTotal')}</dt>
							<dd class="min-w-0 text-foreground tabular-nums">
								{formatBytes(node.memory_total_bytes)}
							</dd>

							<dt class="text-muted-foreground">{t('nodeDetail.config.swapTotal')}</dt>
							<dd class="min-w-0 text-foreground tabular-nums">
								{hardware?.swap_total_bytes != null
									? formatBytes(hardware.swap_total_bytes)
									: '—'}
							</dd>
						</dl>
					</div>
				</div>

				<!-- Storage -->
				<div class="flex min-w-0 flex-col gap-3 bg-card p-4 md:col-span-2">
					<h3 class="text-xs font-medium text-foreground">{t('nodeDetail.config.storage')}</h3>
					{#if hardwareDisks.length === 0}
						<p class="text-xs text-muted-foreground">—</p>
					{:else}
						<div class="divide-y divide-border border border-border">
							{#each hardwareDisks as disk (disk.mount + (disk.device ?? ''))}
								{@const used = Math.max(0, disk.total_bytes - disk.available_bytes)}
								{@const pct = ratioPercent(used, disk.total_bytes)}
								<div
									class="flex flex-col gap-1.5 px-3 py-2.5 sm:flex-row sm:items-center sm:justify-between sm:gap-4"
								>
									<div class="flex min-w-0 flex-col gap-0.5">
										<span class="truncate font-mono text-xs font-medium text-foreground">
											{disk.mount}
										</span>
										{#if disk.device}
											<span class="truncate font-mono text-[11px] text-muted-foreground">
												{disk.device}
											</span>
										{/if}
									</div>
									<div class="flex shrink-0 items-center gap-3">
										<span class="text-xs text-muted-foreground tabular-nums">
											{formatBytes(used)} / {formatBytes(disk.total_bytes)}
										</span>
										<span class="w-12 text-right text-xs font-medium text-foreground tabular-nums">
											{formatPercent(pct)}
										</span>
									</div>
								</div>
							{/each}
						</div>
					{/if}
				</div>

				<!-- GPUs -->
				<div class="flex min-w-0 flex-col gap-3 bg-card p-4 md:col-span-2">
					<h3 class="text-xs font-medium text-foreground">{t('nodeDetail.config.gpus')}</h3>
					{#if hardwareGpus.length === 0}
						<p class="text-xs text-muted-foreground">{t('nodeDetail.usage.noGpuDetected')}</p>
					{:else}
						<div class="divide-y divide-border border border-border">
							{#each hardwareGpus as gpu (gpu.index)}
								<div
									class="flex flex-col gap-1.5 px-3 py-2.5 sm:flex-row sm:items-center sm:justify-between sm:gap-4"
								>
									<div class="flex min-w-0 flex-col gap-0.5">
										<span class="break-words text-xs font-medium text-foreground">
											{gpu.name}
										</span>
										{#if gpu.vendor}
											<span class="text-[11px] text-muted-foreground">{gpu.vendor}</span>
										{/if}
									</div>
									<div class="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs tabular-nums">
										<span class="text-muted-foreground">
											{t('nodeDetail.config.vram')}:
											<span class="text-foreground">
												{gpu.memory_total_bytes != null
													? formatBytes(gpu.memory_total_bytes)
													: '—'}
											</span>
										</span>
										<span class="text-muted-foreground">
											{t('nodeDetail.config.driver')}:
											<span class="font-mono text-foreground">
												{gpu.driver_version?.trim() || '—'}
											</span>
										</span>
									</div>
								</div>
							{/each}
						</div>
					{/if}
				</div>
			</div>
		</section>

		<!-- Usage timeline -->
		<NodeMetricsChart
			samples={metricsQuery.data?.samples ?? []}
			{hardwareGpus}
			bind:range
			isPending={metricsQuery.isPending}
			isError={metricsQuery.isError}
			error={metricsQuery.error}
			dataUpdatedAt={metricsQuery.dataUpdatedAt}
			onRetry={() => void metricsQuery.refetch()}
		/>
	{/if}
</div>
