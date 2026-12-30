<!-- Signal Backplane Job Execution Timeline & Telemetry Panel: live polling, 4-stage bus timeline, mono trace/log area, and admin-only ZIP artifact download. -->
<script lang="ts">
	import { createQuery, useQueryClient } from '@tanstack/svelte-query';
	import AlertCircleIcon from '@lucide/svelte/icons/alert-circle';
	import ArrowRightIcon from '@lucide/svelte/icons/arrow-right';
	import CircleCheckIcon from '@lucide/svelte/icons/circle-check';
	import DownloadIcon from '@lucide/svelte/icons/download';
	import RefreshCwIcon from '@lucide/svelte/icons/refresh-cw';
	import ShieldAlertIcon from '@lucide/svelte/icons/shield-alert';
	import XIcon from '@lucide/svelte/icons/x';
	import { toast } from 'svelte-sonner';
	import { downloadJobArtifact, formatApiError, isTerminalJobStatus } from '$lib/api/client';
	import {
		getFleetQueryKey,
		getJobOptions
	} from '$lib/api/generated/@tanstack/svelte-query.gen';
	import type { JobSummary } from '$lib/api/generated/types.gen';
	import Alert from '$lib/components/app/alert.svelte';
	import Button from '$lib/components/app/button.svelte';
	import Panel from '$lib/components/app/panel.svelte';
	import Spinner from '$lib/components/app/spinner.svelte';
	import StatusBadge from '$lib/components/app/status-badge.svelte';
	import StatusLed from '$lib/components/app/status-led.svelte';
	import { Progress } from '$lib/components/ui/progress/index.js';
	import {
		formatBytes,
		formatJobKind,
		formatNumber,
		formatRelativeTime,
		formatTimestamp,
		type SemanticTone
	} from '$lib/format';
	import { t } from '$lib/i18n';

	let {
		jobId,
		initialJob = null,
		title,
		instanceName = null,
		showInstanceLink = false,
		notifyOnTerminal = false,
		onJobChange,
		onTerminal,
		onDismiss
	}: {
		jobId: string | null;
		initialJob?: JobSummary | null;
		title?: string;
		instanceName?: string | null;
		showInstanceLink?: boolean;
		notifyOnTerminal?: boolean;
		onJobChange?: (job: JobSummary) => void;
		onTerminal?: (job: JobSummary) => void;
		onDismiss?: () => void;
	} = $props();

	const queryClient = useQueryClient();

	const jobQuery = createQuery(() => ({
		...getJobOptions({ path: { id: jobId ?? '' } }),
		enabled: Boolean(jobId),
		refetchInterval: (query) => {
			if (query.state.status === 'error') {
				return false;
			}
			const status = query.state.data?.status;
			if (status && isTerminalJobStatus(status)) {
				return false;
			}
			return 1500;
		}
	}));

	const currentJob = $derived<JobSummary | null>(
		jobQuery.data ?? (initialJob && initialJob.id === jobId ? initialJob : null)
	);
	const formattedError = $derived(jobQuery.isError ? formatApiError(jobQuery.error) : null);

	const resolvedTitle = $derived(title ?? t('jobPanel.titleDefault'));

	const progressValue = $derived.by(() => {
		switch (currentJob?.status) {
			case 'pending':
				return 25;
			case 'running':
				return 65;
			case 'succeeded':
			case 'failed':
				return 100;
			default:
				return 15;
		}
	});

	interface TimelineStage {
		id: string;
		label: string;
		tone: SemanticTone;
		pulse: boolean;
		active: boolean;
		completed: boolean;
	}

	const timelineStages = $derived.by((): ReadonlyArray<TimelineStage> => {
		const status = currentJob?.status ?? 'pending';
		const claimed = Boolean(currentJob?.started_at) || status !== 'pending';
		const terminal = status === 'succeeded' || status === 'failed';

		return [
			{
				id: 'queued',
				label: t('jobPanel.stage.queued'),
				tone: 'ok',
				pulse: status === 'pending',
				active: status === 'pending',
				completed: status !== 'pending'
			},
			{
				id: 'claimed',
				label: t('jobPanel.stage.claimed'),
				tone: claimed ? 'ok' : 'muted',
				pulse: false,
				active: false,
				completed: claimed
			},
			{
				id: 'running',
				label: t('jobPanel.stage.running'),
				tone: status === 'running' ? 'warn' : terminal ? (status === 'failed' ? 'error' : 'ok') : 'muted',
				pulse: status === 'running',
				active: status === 'running',
				completed: terminal
			},
			{
				id: 'terminal',
				label: status === 'failed' ? t('jobPanel.stage.failed') : t('jobPanel.stage.succeeded'),
				tone: status === 'succeeded' ? 'ok' : status === 'failed' ? 'error' : 'muted',
				pulse: false,
				active: terminal,
				completed: terminal
			}
		];
	});

	const resultContainerId = $derived.by(() => {
		const res = currentJob?.result;
		if (!res || typeof res !== 'object') return null;
		const cid = res['container_id'];
		return typeof cid === 'string' && cid.trim().length > 0 ? cid : null;
	});

	const hasDownloadableArtifact = $derived(
		currentJob !== null &&
			currentJob.status === 'succeeded' &&
			(currentJob.kind === 'archive_instance' || currentJob.kind === 'export_instance')
	);

	const artifactMeta = $derived.by(() => {
		const res = currentJob?.result;
		if (!res || typeof res !== 'object') {
			return { fileName: null as string | null, sizeBytes: null as number | null };
		}
		const rawFileName = res['file_name'];
		const fileName =
			typeof rawFileName === 'string' && rawFileName.trim().length > 0
				? rawFileName.trim()
				: null;
		const rawSize = res['size_bytes'];
		const sizeBytes =
			typeof rawSize === 'number' && Number.isFinite(rawSize) && rawSize >= 0
				? rawSize
				: null;
		return { fileName, sizeBytes };
	});

	let isDownloadingArtifact = $state(false);
	let rawDownloadError = $state<unknown>(null);
	const downloadError = $derived(
		rawDownloadError !== null ? formatApiError(rawDownloadError) : null
	);

	let lastJobIdForDownload = $state<string | null>(null);
	$effect(() => {
		if (lastJobIdForDownload !== jobId) {
			lastJobIdForDownload = jobId;
			rawDownloadError = null;
			isDownloadingArtifact = false;
		}
	});

	async function handleDownloadArtifact() {
		if (!currentJob || !hasDownloadableArtifact || isDownloadingArtifact) return;
		isDownloadingArtifact = true;
		rawDownloadError = null;
		try {
			const downloaded = await downloadJobArtifact(currentJob.id, artifactMeta.fileName);
			toast.success(t('toast.artifactDownloaded', { fileName: downloaded.fileName }));
		} catch (error) {
			rawDownloadError = error;
			const formatted = formatApiError(error);
			toast.error(
				formatted.code
					? t('toast.artifactDownloadFailedWithCode', { code: formatted.code })
					: t('toast.artifactDownloadFailed'),
				{
					description: formatted.message
				}
			);
		} finally {
			isDownloadingArtifact = false;
		}
	}

	let lastReportedSignature = $state<string | null>(null);
	let notifiedTerminalJobId = $state<string | null>(null);

	$effect(() => {
		const job = jobQuery.data;
		if (!job) return;

		const signature = `${job.id}:${job.status}:${job.attempts}:${job.finished_at ?? ''}`;
		if (signature !== lastReportedSignature) {
			lastReportedSignature = signature;
			onJobChange?.(job);
		}

		if (notifyOnTerminal && isTerminalJobStatus(job.status) && notifiedTerminalJobId !== job.id) {
			notifiedTerminalJobId = job.id;
			void queryClient.invalidateQueries({ queryKey: getFleetQueryKey() });
			onTerminal?.(job);
		}
	});
</script>

{#if jobId}
	<Panel
		kicker={t('jobPanel.kicker')}
		title={instanceName ? `${resolvedTitle} · ${instanceName}` : resolvedTitle}
		description={currentJob
			? `${formatJobKind(currentJob.kind)} // ${currentJob.id}`
			: t('jobPanel.polling', { jobId })}
	>
		{#snippet actions()}
			{#if currentJob}
				<StatusBadge kind="job" value={currentJob.status} />
			{/if}
			{#if showInstanceLink && currentJob?.instance_id && currentJob.kind !== 'delete_instance' && currentJob.kind !== 'archive_instance'}
				<Button
					variant="outline"
					size="xs"
					class="min-h-9 font-mono text-[10px] sm:min-h-0"
					href={`/instances/${encodeURIComponent(currentJob.instance_id)}`}
				>
					<span>{t('jobPanel.openInstance')}</span>
					<ArrowRightIcon class="size-3" />
				</Button>
			{/if}
			<Button
				variant="outline"
				size="xs"
				class="min-h-9 font-mono text-[10px] sm:min-h-0"
				disabled={jobQuery.isFetching}
				onclick={() => jobQuery.refetch()}
				aria-label={t('jobPanel.refreshAria')}
			>
				{#if jobQuery.isFetching}
					<Spinner class="size-3" />
				{:else}
					<RefreshCwIcon class="size-3" />
				{/if}
				<span>{t('common.refresh')}</span>
			</Button>
			{#if onDismiss}
				<Button
					variant="ghost"
					size="xs"
					class="min-h-9 min-w-9 sm:min-h-0 sm:min-w-0"
					onclick={onDismiss}
					aria-label={t('jobPanel.dismissAria')}
				>
					<XIcon class="size-3" />
				</Button>
			{/if}
		{/snippet}

		<div class="flex min-w-0 flex-col gap-3">
			{#if jobQuery.isError && formattedError}
				<Alert
					variant="destructive"
					title={formattedError.code
						? t('jobPanel.fetchErrorTitleWithCode', { code: formattedError.code })
						: t('jobPanel.fetchErrorTitle')}
					description={formattedError.message}
				>
					{#snippet icon()}
						<AlertCircleIcon />
					{/snippet}
					{#if formattedError.details}
						<p class="mt-1 break-all font-mono text-[11px]">{formattedError.details}</p>
					{/if}
					{#snippet action()}
						<Button variant="outline" size="xs" onclick={() => jobQuery.refetch()}>
							{t('common.retry')}
						</Button>
					{/snippet}
				</Alert>
			{/if}

			{#if currentJob}
				<!-- 4-Stage Bus Execution Timeline -->
				<div class="grid grid-cols-2 gap-px border border-border bg-border sm:grid-cols-4">
					{#each timelineStages as stage (stage.id)}
						<div
							class="flex items-center gap-2 bg-background/80 px-2.5 py-1.5 font-mono text-[10px] uppercase tracking-[0.06em] {stage.active
								? 'text-foreground'
								: stage.completed
									? 'text-foreground/85'
									: 'text-muted-foreground'}"
						>
							<StatusLed tone={stage.tone} pulse={stage.pulse} size="xs" />
							<span class="truncate">{stage.label}</span>
						</div>
					{/each}
				</div>

				{#if !isTerminalJobStatus(currentJob.status)}
					<div class="flex flex-col gap-1.5 border border-border bg-background/60 p-2.5">
						<div
							class="flex flex-wrap items-center justify-between gap-2 font-mono text-[11px] text-muted-foreground"
						>
							<span class="inline-flex min-w-0 items-center gap-1.5 break-words text-foreground">
								<Spinner class="size-3 shrink-0 bp-signal-text" />
								<span>
									{currentJob.status === 'pending'
										? t('jobPanel.pendingStatus')
										: t('jobPanel.runningStatus')}
								</span>
							</span>
							<span class="shrink-0 font-mono tabular-nums">
								{t('jobPanel.attempt', { count: formatNumber(currentJob.attempts) })}
							</span>
						</div>
						<Progress value={progressValue} max={100} class="h-1 rounded-none" />
					</div>
				{:else if currentJob.status === 'failed'}
					<Alert
						variant="destructive"
						title={t('jobPanel.failedTitle', { kind: formatJobKind(currentJob.kind) })}
						description={currentJob.error ?? t('jobPanel.failedNoDetails')}
					>
						{#snippet icon()}
							<AlertCircleIcon />
						{/snippet}
					</Alert>
				{:else if currentJob.status === 'succeeded'}
					<div
						class="flex flex-col gap-2.5 border border-primary/40 bg-[var(--bp-signal-dim)] px-3 py-2.5 text-xs sm:flex-row sm:flex-wrap sm:items-center sm:justify-between"
					>
						<div class="flex min-w-0 flex-col gap-1">
							<span class="inline-flex items-center gap-1.5 font-mono text-xs font-semibold text-foreground">
								<CircleCheckIcon class="size-3.5 shrink-0 bp-signal-text" />
								<span class="break-words">
									{#if hasDownloadableArtifact && artifactMeta.fileName}
										{t('jobPanel.artifactReady', { fileName: artifactMeta.fileName })}
									{:else}
										{t('jobPanel.completed', { kind: formatJobKind(currentJob.kind) })}
									{/if}
								</span>
							</span>
							{#if hasDownloadableArtifact}
								<div
									class="flex flex-wrap items-center gap-x-2.5 gap-y-0.5 font-mono text-[10px] text-muted-foreground"
								>
									{#if artifactMeta.sizeBytes !== null}
										<span class="tabular-nums text-foreground">
											{t('jobPanel.artifactSize', {
												size: formatBytes(artifactMeta.sizeBytes)
											})}
										</span>
									{/if}
									<span class="inline-flex items-center gap-1">
										<ShieldAlertIcon class="size-3 shrink-0 bp-warn-text" />
										<span>{t('jobPanel.artifactSecurityNote')}</span>
									</span>
								</div>
							{:else if resultContainerId}
								<span class="font-mono text-[10px] text-muted-foreground">
									{t('jobPanel.containerShort', { id: resultContainerId.slice(0, 12) })}
								</span>
							{/if}
						</div>

						{#if hasDownloadableArtifact}
							<Button
								variant="default"
								size="sm"
								class="min-h-11 w-full shrink-0 font-mono text-[11px] uppercase tracking-[0.04em] sm:min-h-0 sm:w-auto"
								disabled={isDownloadingArtifact}
								onclick={() => void handleDownloadArtifact()}
							>
								{#if isDownloadingArtifact}
									<Spinner class="size-3" />
									<span>{t('actions.downloadingZip')}</span>
								{:else}
									<DownloadIcon class="size-3" />
									<span>{t('actions.downloadZip')}</span>
								{/if}
							</Button>
						{/if}
					</div>

					{#if downloadError}
						<Alert
							variant="destructive"
							title={downloadError.code
								? t('jobPanel.artifactDownloadErrorTitleWithCode', {
										code: downloadError.code
									})
								: t('jobPanel.artifactDownloadErrorTitle')}
							description={downloadError.message}
						>
							{#snippet icon()}
								<AlertCircleIcon />
							{/snippet}
							{#if downloadError.details}
								<p class="mt-1 break-all font-mono text-[11px]">{downloadError.details}</p>
							{/if}
							{#snippet action()}
								<Button
									variant="outline"
									size="xs"
									onclick={() => (rawDownloadError = null)}
								>
									{t('common.dismiss')}
								</Button>
							{/snippet}
						</Alert>
					{/if}
				{/if}

				<!-- Monospace Job Telemetry Footer -->
				<div
					class="grid grid-cols-2 gap-x-4 gap-y-2 border-t border-border pt-2.5 font-mono text-[11px] text-muted-foreground sm:grid-cols-5"
				>
					<div class="col-span-2 flex min-w-0 flex-col sm:col-span-1">
						<span class="bp-kicker">{t('jobPanel.meta.jobId')}</span>
						<span class="truncate text-foreground" title={currentJob.id}>
							{currentJob.id}
						</span>
					</div>
					<div class="flex min-w-0 flex-col">
						<span class="bp-kicker">{t('jobPanel.meta.attempts')}</span>
						<span class="text-foreground tabular-nums">
							{formatNumber(currentJob.attempts)}
						</span>
					</div>
					<div class="flex min-w-0 flex-col">
						<span class="bp-kicker">{t('jobPanel.meta.created')}</span>
						<span
							class="truncate text-foreground tabular-nums"
							title={formatTimestamp(currentJob.created_at)}
						>
							{formatRelativeTime(currentJob.created_at)}
						</span>
					</div>
					<div class="flex min-w-0 flex-col">
						<span class="bp-kicker">{t('jobPanel.meta.started')}</span>
						<span
							class="truncate text-foreground tabular-nums"
							title={formatTimestamp(currentJob.started_at)}
						>
							{currentJob.started_at ? formatRelativeTime(currentJob.started_at) : '—'}
						</span>
					</div>
					<div class="flex min-w-0 flex-col">
						<span class="bp-kicker">{t('jobPanel.meta.finished')}</span>
						<span
							class="truncate text-foreground tabular-nums"
							title={formatTimestamp(currentJob.finished_at)}
						>
							{currentJob.finished_at ? formatRelativeTime(currentJob.finished_at) : '—'}
						</span>
					</div>
				</div>
			{:else if jobQuery.isPending}
				<div class="flex items-center gap-2 font-mono text-xs text-muted-foreground">
					<Spinner class="size-3.5" />
					<span>{t('jobPanel.loading')}</span>
				</div>
			{/if}
		</div>
	</Panel>
{/if}
