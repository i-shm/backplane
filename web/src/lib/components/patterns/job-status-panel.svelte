<script lang="ts">
	import { createQuery, useQueryClient } from '@tanstack/svelte-query';
	import AlertCircleIcon from '@lucide/svelte/icons/alert-circle';
	import ArrowRightIcon from '@lucide/svelte/icons/arrow-right';
	import CircleCheckIcon from '@lucide/svelte/icons/circle-check';
	import RefreshCwIcon from '@lucide/svelte/icons/refresh-cw';
	import XIcon from '@lucide/svelte/icons/x';
	import { formatApiError, isTerminalJobStatus } from '$lib/api/client';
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
	import { Progress } from '$lib/components/ui/progress/index.js';
	import {
		formatJobKind,
		formatNumber,
		formatRelativeTime,
		formatTimestamp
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

	const resultContainerId = $derived.by(() => {
		const res = currentJob?.result;
		if (!res || typeof res !== 'object') return null;
		const cid = res['container_id'];
		return typeof cid === 'string' && cid.trim().length > 0 ? cid : null;
	});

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
		title={instanceName ? `${resolvedTitle} · ${instanceName}` : resolvedTitle}
		description={currentJob
			? `${formatJobKind(currentJob.kind)} (${currentJob.id})`
			: t('jobPanel.polling', { jobId })}
	>
		{#snippet actions()}
			{#if currentJob}
				<StatusBadge kind="job" value={currentJob.status} />
			{/if}
			{#if showInstanceLink && currentJob?.instance_id && currentJob.kind !== 'delete_instance'}
				<Button
					variant="outline"
					size="xs"
					href={`/instances/${encodeURIComponent(currentJob.instance_id)}`}
				>
					<span>{t('jobPanel.openInstance')}</span>
					<ArrowRightIcon class="size-3" />
				</Button>
			{/if}
			<Button
				variant="outline"
				size="xs"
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
					onclick={onDismiss}
					aria-label={t('jobPanel.dismissAria')}
				>
					<XIcon class="size-3" />
				</Button>
			{/if}
		{/snippet}

		<div class="flex flex-col gap-2.5">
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
						<p class="mt-1 font-mono text-[11px]">{formattedError.details}</p>
					{/if}
					{#snippet action()}
						<Button variant="outline" size="xs" onclick={() => jobQuery.refetch()}>
							{t('common.retry')}
						</Button>
					{/snippet}
				</Alert>
			{/if}

			{#if currentJob}
				{#if !isTerminalJobStatus(currentJob.status)}
					<div class="flex flex-col gap-1.5">
						<div class="flex items-center justify-between gap-2 text-[11px] text-muted-foreground">
							<span class="inline-flex items-center gap-1.5">
								<Spinner class="size-3" />
								<span>
									{currentJob.status === 'pending'
										? t('jobPanel.pendingStatus')
										: t('jobPanel.runningStatus')}
								</span>
							</span>
							<span class="font-mono tabular-nums">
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
						class="flex flex-wrap items-center justify-between gap-2 border border-border bg-muted/30 px-2.5 py-1.5 text-xs"
					>
						<span class="inline-flex items-center gap-1.5 font-medium text-foreground">
							<CircleCheckIcon class="size-3.5 text-foreground" />
							<span>{t('jobPanel.completed', { kind: formatJobKind(currentJob.kind) })}</span>
						</span>
						{#if resultContainerId}
							<span class="font-mono text-[11px] text-muted-foreground">
								{t('jobPanel.containerShort', { id: resultContainerId.slice(0, 12) })}
							</span>
						{/if}
					</div>
				{/if}

				<div
					class="grid grid-cols-2 gap-x-4 gap-y-1 border-t border-border pt-2 text-[11px] text-muted-foreground sm:grid-cols-4"
				>
					<div class="flex flex-col">
						<span class="text-[10px] uppercase tracking-wider">{t('jobPanel.meta.jobId')}</span>
						<span class="truncate font-mono text-foreground" title={currentJob.id}>
							{currentJob.id}
						</span>
					</div>
					<div class="flex flex-col">
						<span class="text-[10px] uppercase tracking-wider">
							{t('jobPanel.meta.attempts')}
						</span>
						<span class="font-mono text-foreground tabular-nums">
							{formatNumber(currentJob.attempts)}
						</span>
					</div>
					<div class="flex flex-col">
						<span class="text-[10px] uppercase tracking-wider">{t('jobPanel.meta.created')}</span>
						<span
							class="text-foreground tabular-nums"
							title={formatTimestamp(currentJob.created_at)}
						>
							{formatRelativeTime(currentJob.created_at)}
						</span>
					</div>
					<div class="flex flex-col">
						<span class="text-[10px] uppercase tracking-wider">
							{t('jobPanel.meta.finished')}
						</span>
						<span
							class="text-foreground tabular-nums"
							title={formatTimestamp(currentJob.finished_at)}
						>
							{currentJob.finished_at ? formatRelativeTime(currentJob.finished_at) : '—'}
						</span>
					</div>
				</div>
			{:else if jobQuery.isPending}
				<div class="flex items-center gap-2 text-xs text-muted-foreground">
					<Spinner class="size-3.5" />
					<span>{t('jobPanel.loading')}</span>
				</div>
			{/if}
		</div>
	</Panel>
{/if}
