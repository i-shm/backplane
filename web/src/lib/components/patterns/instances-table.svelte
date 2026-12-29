<script lang="ts">
	import { createMutation, useQueryClient } from '@tanstack/svelte-query';
	import { createColumnHelper, renderSnippet } from '@tanstack/svelte-table';
	import ArrowRightIcon from '@lucide/svelte/icons/arrow-right';
	import BoxIcon from '@lucide/svelte/icons/box';
	import EllipsisIcon from '@lucide/svelte/icons/ellipsis';
	import ExternalLinkIcon from '@lucide/svelte/icons/external-link';
	import PlayIcon from '@lucide/svelte/icons/play';
	import RotateCwIcon from '@lucide/svelte/icons/rotate-cw';
	import SquareIcon from '@lucide/svelte/icons/square';
	import TrashIcon from '@lucide/svelte/icons/trash';
	import { toast } from 'svelte-sonner';
	import { createIdempotencyKey, formatApiError } from '$lib/api/client';
	import {
		getFleetQueryKey,
		postInstanceActionMutation
	} from '$lib/api/generated/@tanstack/svelte-query.gen';
	import type {
		HealthStatus,
		InstanceAction,
		InstanceState,
		InstanceSummary,
		JobSummary,
		NodeSummary
	} from '$lib/api/generated/types.gen';
	import Button from '$lib/components/app/button.svelte';
	import CopyDigest from '$lib/components/app/copy-digest.svelte';
	import DataTable, {
		type BackplaneTableFeatures
	} from '$lib/components/app/data-table.svelte';
	import EmptyState from '$lib/components/app/empty-state.svelte';
	import Input from '$lib/components/app/input.svelte';
	import Panel from '$lib/components/app/panel.svelte';
	import SelectFilter, {
		type SelectOption
	} from '$lib/components/app/select-filter.svelte';
	import Spinner from '$lib/components/app/spinner.svelte';
	import StatusBadge from '$lib/components/app/status-badge.svelte';
	import RemoveInstanceDialog from '$lib/components/patterns/remove-instance-dialog.svelte';
	import * as DropdownMenu from '$lib/components/ui/dropdown-menu/index.js';
	import {
		detectVersionDrift,
		formatHealthStatus,
		formatInstanceAction,
		formatInstanceProfile,
		formatInstanceState,
		formatJobStatus,
		formatNumber,
		formatPortMapping,
		formatRelativeTime,
		formatTimestamp,
		formatVersionDriftReason,
		splitImageReference,
		type VersionDriftInfo
	} from '$lib/format';
	import { t } from '$lib/i18n';

	let {
		instances,
		nodes,
		onJobStarted
	}: {
		instances: InstanceSummary[];
		nodes: NodeSummary[];
		onJobStarted?: (job: JobSummary, instanceName: string) => void;
	} = $props();

	const queryClient = useQueryClient();

	let search = $state('');
	let stateFilter = $state<string>('all');
	let ownershipFilter = $state<string>('all');
	let pendingInstanceId = $state<string | null>(null);
	let removeTarget = $state<InstanceSummary | null>(null);
	let removeDialogOpen = $state(false);

	const actionMutation = createMutation(() => ({
		...postInstanceActionMutation()
	}));

	async function triggerRowAction(instance: InstanceSummary, action: InstanceAction) {
		if (instance.managed !== true || actionMutation.isPending) return;
		pendingInstanceId = instance.id;
		try {
			const response = await actionMutation.mutateAsync({
				path: { id: instance.id },
				body: { action },
				headers: {
					'Idempotency-Key': createIdempotencyKey(`web-${action}`)
				}
			});
			toast.success(
				t('toast.actionQueued', {
					action: formatInstanceAction(action),
					name: instance.name
				}),
				{
					description: t('toast.jobDetail', {
						id: response.job.id,
						status: formatJobStatus(response.job.status)
					})
				}
			);
			void queryClient.invalidateQueries({ queryKey: getFleetQueryKey() });
			onJobStarted?.(response.job, instance.name);
		} catch (error) {
			const formatted = formatApiError(error);
			toast.error(
				formatted.code
					? t('toast.actionFailedWithCode', {
							action: formatInstanceAction(action),
							code: formatted.code
						})
					: t('toast.actionFailed', { action: formatInstanceAction(action) }),
				{
					description: formatted.message
				}
			);
		} finally {
			pendingInstanceId = null;
		}
	}

	function requestRemove(instance: InstanceSummary) {
		removeTarget = instance;
		removeDialogOpen = true;
	}

	const stateOptions = $derived<ReadonlyArray<SelectOption>>([
		{ value: 'all', label: t('instances.filter.allStates') },
		{ value: 'running', label: formatInstanceState('running') },
		{ value: 'degraded', label: formatInstanceState('degraded') },
		{ value: 'stopped', label: formatInstanceState('stopped') },
		{ value: 'failed', label: formatInstanceState('failed') },
		{ value: 'pending', label: formatInstanceState('pending') },
		{ value: 'provisioning', label: formatInstanceState('provisioning') },
		{ value: 'deleting', label: formatInstanceState('deleting') }
	]);

	const ownershipOptions = $derived<ReadonlyArray<SelectOption>>([
		{ value: 'all', label: t('instances.filter.allOwnership') },
		{ value: 'managed', label: t('status.ownership.managed') },
		{ value: 'discovered', label: t('status.ownership.discovered') }
	]);

	const nodeById = $derived.by(() => {
		const map = new Map<string, NodeSummary>();
		for (const node of nodes) {
			map.set(node.id, node);
		}
		return map;
	});

	const driftById = $derived.by(() => {
		const map = new Map<string, VersionDriftInfo>();
		for (const item of instances) {
			const drift = detectVersionDrift(item, instances);
			if (drift) {
				map.set(item.id, drift);
			}
		}
		return map;
	});

	const filteredInstances = $derived.by(() => {
		const term = search.trim().toLowerCase();
		return instances.filter((instance) => {
			if (stateFilter !== 'all' && instance.state !== (stateFilter as InstanceState)) {
				return false;
			}
			if (ownershipFilter === 'managed' && instance.managed !== true) {
				return false;
			}
			if (ownershipFilter === 'discovered' && instance.managed === true) {
				return false;
			}
			if (!term) return true;
			const nodeName = nodeById.get(instance.node_id)?.name ?? instance.node_id;
			const portsText = (instance.ports ?? []).map(formatPortMapping).join(' ');
			const haystack = [
				instance.name,
				instance.id,
				nodeName,
				instance.managed ? 'managed' : 'discovered unmanaged',
				instance.managed ? t('status.ownership.managed') : t('status.ownership.discovered'),
				instance.profile ?? '',
				formatInstanceProfile(instance.profile),
				instance.version ?? '',
				instance.image_digest ?? '',
				instance.state,
				formatInstanceState(instance.state),
				instance.health,
				formatHealthStatus(instance.health),
				instance.image,
				instance.url ?? '',
				portsText
			]
				.join(' ')
				.toLowerCase();
			return haystack.includes(term);
		});
	});

	const hasActiveFilters = $derived(
		search.trim().length > 0 || stateFilter !== 'all' || ownershipFilter !== 'all'
	);

	function clearFilters() {
		search = '';
		stateFilter = 'all';
		ownershipFilter = 'all';
	}

	const columnHelper = createColumnHelper<BackplaneTableFeatures, InstanceSummary>();

	const columns = $derived([
		columnHelper.accessor('name', {
			header: t('instances.col.instance'),
			cell: (info) => renderSnippet(instanceNameCell, { instance: info.row.original })
		}),
		columnHelper.accessor((row) => nodeById.get(row.node_id)?.name ?? row.node_id, {
			id: 'node',
			header: t('instances.col.node'),
			cell: (info) => renderSnippet(instanceNodeCell, { nodeId: info.row.original.node_id })
		}),
		columnHelper.accessor((row) => (row.managed ? 'managed' : 'discovered'), {
			id: 'managed',
			header: t('instances.col.ownership'),
			cell: (info) =>
				renderSnippet(instanceManagedCell, { managed: Boolean(info.row.original.managed) })
		}),
		columnHelper.accessor('state', {
			header: t('instances.col.state'),
			cell: (info) => renderSnippet(instanceStateCell, { state: info.getValue() })
		}),
		columnHelper.accessor('health', {
			header: t('instances.col.health'),
			cell: (info) => renderSnippet(instanceHealthCell, { health: info.getValue() })
		}),
		columnHelper.accessor('image', {
			header: t('instances.col.runtime'),
			cell: (info) => renderSnippet(instanceRuntimeCell, { instance: info.row.original })
		}),
		columnHelper.accessor(
			(row) =>
				row.url ??
				(row.ports && row.ports.length > 0 ? row.ports.map(formatPortMapping).join(', ') : ''),
			{
				id: 'endpoint',
				header: t('instances.col.endpoint'),
				cell: (info) => renderSnippet(instanceEndpointCell, { instance: info.row.original })
			}
		),
		columnHelper.accessor('updated_at', {
			header: t('instances.col.updated'),
			cell: (info) => renderSnippet(instanceUpdatedCell, { iso: info.getValue() })
		}),
		columnHelper.display({
			id: 'actions',
			header: t('instances.col.actions'),
			enableSorting: false,
			cell: (info) => renderSnippet(instanceActionsCell, { instance: info.row.original })
		})
	]);
</script>

{#snippet instanceNameCell({ instance }: { instance: InstanceSummary })}
	<div class="flex flex-col leading-tight">
		<a
			href={`/instances/${encodeURIComponent(instance.id)}`}
			class="font-medium text-foreground underline-offset-2 hover:underline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
		>
			{instance.name}
		</a>
		<span class="font-mono text-[11px] text-muted-foreground">{instance.id}</span>
	</div>
{/snippet}

{#snippet instanceNodeCell({ nodeId }: { nodeId: string })}
	{@const host = nodeById.get(nodeId)}
	{#if host}
		<div class="flex items-center gap-1.5">
			<span>{host.name}</span>
			{#if host.status !== 'online'}
				<StatusBadge kind="node" value={host.status} />
			{/if}
		</div>
	{:else}
		<span class="font-mono text-[11px] text-muted-foreground">{nodeId}</span>
	{/if}
{/snippet}

{#snippet instanceManagedCell({ managed }: { managed: boolean })}
	<StatusBadge kind="managed" value={managed} />
{/snippet}

{#snippet instanceStateCell({ state }: { state: InstanceState })}
	<StatusBadge kind="instance" value={state} />
{/snippet}

{#snippet instanceHealthCell({ health }: { health: HealthStatus })}
	<StatusBadge kind="health" value={health} />
{/snippet}

{#snippet instanceRuntimeCell({ instance }: { instance: InstanceSummary })}
	{@const parts = splitImageReference(instance.image)}
	{@const drift = driftById.get(instance.id) ?? null}
	{@const versionText = instance.version?.trim() || null}
	{@const showDesktopBadge = instance.profile === 'desktop' || instance.desktop_status != null}
	<div class="flex max-w-72 flex-col gap-1 leading-tight">
		<div class="flex flex-wrap items-center gap-1">
			<StatusBadge kind="profile" value={instance.profile} />
			<span
				class="font-mono text-[11px] {versionText ? 'font-medium text-foreground' : 'text-muted-foreground'}"
			>
				{versionText ?? t('runtime.versionUnknown')}
			</span>
			{#if drift}
				<StatusBadge kind="drift" title={formatVersionDriftReason(drift)} />
			{/if}
			{#if showDesktopBadge}
				<StatusBadge
					kind="desktop"
					value={instance.desktop_status}
					profile={instance.profile}
					compact
				/>
			{/if}
		</div>
		<span class="truncate font-mono text-[11px] text-foreground" title={instance.image}>
			{parts.shortName}{#if parts.tag}{parts.tag.startsWith('@') ? parts.tag : `:${parts.tag}`}{/if}
		</span>
		<div class="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[11px] text-muted-foreground">
			<CopyDigest digest={instance.image_digest} />
			{#if instance.image_created_at}
				<span
					class="truncate tabular-nums"
					title={formatTimestamp(instance.image_created_at)}
				>
					{formatRelativeTime(instance.image_created_at)}
				</span>
			{:else}
				<span>{t('runtime.createdUnknown')}</span>
			{/if}
		</div>
	</div>
{/snippet}

{#snippet instanceEndpointCell({ instance }: { instance: InstanceSummary })}
	{@const portsText =
		instance.ports && instance.ports.length > 0
			? instance.ports.map(formatPortMapping).join(', ')
			: null}
	{#if instance.url}
		<div class="flex max-w-56 flex-col leading-tight">
			<a
				href={instance.url}
				target="_blank"
				rel="noopener noreferrer"
				class="inline-flex items-center gap-1 truncate font-mono text-[11px] text-foreground underline underline-offset-2 hover:text-muted-foreground"
				title={instance.url}
			>
				<span class="truncate">{instance.url}</span>
				<ExternalLinkIcon class="size-3 shrink-0" />
			</a>
			{#if portsText}
				<span class="truncate font-mono text-[11px] text-muted-foreground" title={portsText}>
					{portsText}
				</span>
			{/if}
		</div>
	{:else if portsText}
		<span
			class="block max-w-56 truncate font-mono text-[11px] text-foreground"
			title={portsText}
		>
			{portsText}
		</span>
	{:else}
		<span class="text-muted-foreground">—</span>
	{/if}
{/snippet}

{#snippet instanceUpdatedCell({ iso }: { iso: string })}
	<span class="text-[11px] text-muted-foreground tabular-nums" title={formatTimestamp(iso)}>
		{formatRelativeTime(iso)}
	</span>
{/snippet}

{#snippet instanceActionsCell({ instance }: { instance: InstanceSummary })}
	{#if instance.managed === true}
		{@const isRowBusy =
			pendingInstanceId === instance.id ||
			actionMutation.isPending ||
			instance.state === 'deleting'}
		<DropdownMenu.Root>
			<DropdownMenu.Trigger>
				{#snippet child({ props })}
					<Button
						variant="ghost"
						size="xs"
						class="size-6 p-0"
						disabled={isRowBusy}
						aria-label={t('instances.actions.menuAria', { name: instance.name })}
						{...props}
					>
						{#if pendingInstanceId === instance.id}
							<Spinner class="size-3" />
						{:else}
							<EllipsisIcon class="size-3.5" />
						{/if}
					</Button>
				{/snippet}
			</DropdownMenu.Trigger>
			<DropdownMenu.Content
				align="end"
				class="w-40 rounded-none border border-border ring-0 shadow-none"
			>
				<DropdownMenu.Item
					class="min-h-9 rounded-none text-xs md:min-h-0"
					disabled={isRowBusy || instance.state === 'running'}
					onSelect={() => void triggerRowAction(instance, 'start')}
				>
					<PlayIcon class="size-3" />
					<span>{t('actions.start')}</span>
				</DropdownMenu.Item>
				<DropdownMenu.Item
					class="min-h-9 rounded-none text-xs md:min-h-0"
					disabled={isRowBusy || instance.state === 'stopped'}
					onSelect={() => void triggerRowAction(instance, 'stop')}
				>
					<SquareIcon class="size-3" />
					<span>{t('actions.stop')}</span>
				</DropdownMenu.Item>
				<DropdownMenu.Item
					class="min-h-9 rounded-none text-xs md:min-h-0"
					disabled={isRowBusy}
					onSelect={() => void triggerRowAction(instance, 'restart')}
				>
					<RotateCwIcon class="size-3" />
					<span>{t('actions.restart')}</span>
				</DropdownMenu.Item>
				<DropdownMenu.Separator />
				<DropdownMenu.Item
					variant="destructive"
					class="min-h-9 rounded-none text-xs md:min-h-0"
					disabled={isRowBusy}
					onSelect={() => requestRemove(instance)}
				>
					<TrashIcon class="size-3" />
					<span>{t('actions.remove')}</span>
				</DropdownMenu.Item>
			</DropdownMenu.Content>
		</DropdownMenu.Root>
	{:else}
		<span
			class="text-[11px] text-muted-foreground"
			title={t('instances.actions.readOnlyTooltip')}
		>
			—
		</span>
	{/if}
{/snippet}

<Panel
	title={t('instances.title', {
		shown: formatNumber(filteredInstances.length),
		total: formatNumber(instances.length)
	})}
	description={t('instances.description')}
	noPadding
>
	{#snippet actions()}
		{#if instances.length > 0}
			<div
				class="grid w-full grid-cols-1 gap-2 sm:grid-cols-2 md:flex md:w-auto md:flex-wrap md:items-center"
			>
				<Input
					bind:value={search}
					type="search"
					placeholder={t('instances.filter.searchPlaceholder')}
					aria-label={t('instances.filter.searchAria')}
					class="min-h-9 w-full sm:col-span-2 md:col-span-1 md:min-h-0 md:w-44"
				/>
				<SelectFilter
					bind:value={ownershipFilter}
					options={ownershipOptions}
					ariaLabel={t('instances.filter.ownershipAria')}
				/>
				<SelectFilter
					bind:value={stateFilter}
					options={stateOptions}
					ariaLabel={t('instances.filter.stateAria')}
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

	{#if instances.length === 0}
		<div class="p-3">
			<EmptyState
				title={t('instances.empty.title')}
				description={t('instances.empty.description')}
			>
				{#snippet icon()}
					<BoxIcon />
				{/snippet}
			</EmptyState>
		</div>
	{:else}
		<!-- Desktop table (md+) -->
		<div class="hidden md:block">
			<DataTable data={filteredInstances} {columns} initialSorting={[{ id: 'name', desc: false }]}>
				{#snippet empty()}
					<div class="flex items-center justify-between gap-2 py-2">
						<span class="text-xs text-muted-foreground">{t('instances.empty.filtered')}</span>
						<Button variant="outline" size="sm" onclick={clearFilters}>
							{t('common.resetFilters')}
						</Button>
					</div>
				{/snippet}
			</DataTable>
		</div>

		<!-- Mobile stacked cards (< md) -->
		<div class="divide-y divide-border md:hidden">
			{#if filteredInstances.length === 0}
				<div class="flex flex-col gap-2.5 p-3">
					<span class="text-xs text-muted-foreground">{t('instances.empty.filtered')}</span>
					<Button variant="outline" size="sm" class="min-h-11 w-full" onclick={clearFilters}>
						{t('common.resetFilters')}
					</Button>
				</div>
			{:else}
				{#each filteredInstances as instance (instance.id)}
					{@const host = nodeById.get(instance.node_id)}
					{@const imageParts = splitImageReference(instance.image)}
					{@const drift = driftById.get(instance.id) ?? null}
					{@const versionText = instance.version?.trim() || null}
					{@const showDesktopBadge =
						instance.profile === 'desktop' || instance.desktop_status != null}
					{@const portsText =
						instance.ports && instance.ports.length > 0
							? instance.ports.map(formatPortMapping).join(', ')
							: null}
					{@const isRowBusy =
						pendingInstanceId === instance.id ||
						actionMutation.isPending ||
						instance.state === 'deleting'}
					<article class="flex min-w-0 flex-col gap-2.5 p-3">
						<div class="flex min-w-0 flex-col gap-1.5">
							<div class="flex min-w-0 items-start justify-between gap-2">
								<a
									href={`/instances/${encodeURIComponent(instance.id)}`}
									class="flex min-h-11 min-w-0 flex-1 flex-col justify-center leading-snug outline-none focus-visible:ring-2 focus-visible:ring-ring"
								>
									<span class="break-words text-xs font-semibold text-foreground underline-offset-2 hover:underline">
										{instance.name}
									</span>
									<span class="break-all font-mono text-[11px] text-muted-foreground">
										{instance.id}
									</span>
								</a>
								<Button
									variant="outline"
									size="sm"
									href={`/instances/${encodeURIComponent(instance.id)}`}
									class="min-h-11 shrink-0 px-2.5"
								>
									<span>{t('actions.viewDetails')}</span>
									<ArrowRightIcon class="size-3" />
								</Button>
							</div>

							<div class="flex flex-wrap items-center gap-1.5">
								<StatusBadge kind="managed" value={Boolean(instance.managed)} />
								<StatusBadge kind="profile" value={instance.profile} />
								<StatusBadge kind="instance" value={instance.state} />
								<StatusBadge kind="health" value={instance.health} />
								{#if drift}
									<StatusBadge kind="drift" title={formatVersionDriftReason(drift)} />
								{/if}
							</div>
						</div>

						<dl class="grid grid-cols-2 gap-x-3 gap-y-2 border-t border-border pt-2 text-xs">
							<div class="flex min-w-0 flex-col gap-0.5">
								<dt class="text-[11px] text-muted-foreground">{t('instances.col.node')}</dt>
								<dd class="flex min-w-0 flex-wrap items-center gap-1 text-foreground">
									<span class="truncate">{host?.name ?? instance.node_id}</span>
									{#if host && host.status !== 'online'}
										<StatusBadge kind="node" value={host.status} />
									{/if}
								</dd>
							</div>

							<div class="flex min-w-0 flex-col gap-0.5 tabular-nums">
								<dt class="text-[11px] text-muted-foreground">{t('instances.col.updated')}</dt>
								<dd class="truncate text-foreground" title={formatTimestamp(instance.updated_at)}>
									{formatRelativeTime(instance.updated_at)}
								</dd>
							</div>

							<div class="flex min-w-0 flex-col gap-0.5">
								<dt class="text-[11px] text-muted-foreground">{t('instances.card.version')}</dt>
								<dd class="truncate font-mono text-[11px] {versionText ? 'text-foreground' : 'text-muted-foreground'}">
									{versionText ?? t('runtime.versionUnknown')}
								</dd>
							</div>

							<div class="flex min-w-0 flex-col gap-0.5 tabular-nums">
								<dt class="text-[11px] text-muted-foreground">{t('instances.card.imageCreated')}</dt>
								<dd
									class="truncate text-[11px] {instance.image_created_at ? 'text-foreground' : 'text-muted-foreground'}"
									title={formatTimestamp(instance.image_created_at)}
								>
									{instance.image_created_at
										? formatRelativeTime(instance.image_created_at)
										: t('runtime.createdUnknown')}
								</dd>
							</div>

							<div class="col-span-2 flex min-w-0 flex-col gap-0.5">
								<dt class="text-[11px] text-muted-foreground">{t('instances.col.image')}</dt>
								<dd class="break-all font-mono text-[11px] text-foreground" title={instance.image}>
									{imageParts.shortName}{#if imageParts.tag}{imageParts.tag.startsWith('@') ? imageParts.tag : `:${imageParts.tag}`}{/if}
								</dd>
							</div>

							<div class="col-span-2 flex min-w-0 flex-col gap-0.5">
								<dt class="text-[11px] text-muted-foreground">{t('instances.card.digest')}</dt>
								<dd class="min-w-0">
									<CopyDigest digest={instance.image_digest} />
								</dd>
							</div>

							{#if showDesktopBadge}
								<div class="col-span-2 flex min-w-0 flex-col gap-1">
									<dt class="text-[11px] text-muted-foreground">{t('instances.card.desktop')}</dt>
									<dd class="flex flex-wrap items-center gap-1.5">
										<StatusBadge
											kind="desktop"
											value={instance.desktop_status}
											profile={instance.profile}
										/>
									</dd>
								</div>
							{/if}

							{#if drift}
								<div class="col-span-2 border border-border bg-muted/30 px-2 py-1.5 text-[11px] text-foreground">
									{formatVersionDriftReason(drift)}
								</div>
							{/if}

							{#if instance.url || portsText}
								<div class="col-span-2 flex min-w-0 flex-col gap-0.5">
									<dt class="text-[11px] text-muted-foreground">{t('instances.col.endpoint')}</dt>
									<dd class="flex min-w-0 flex-col gap-0.5 font-mono text-[11px]">
										{#if instance.url}
											<a
												href={instance.url}
												target="_blank"
												rel="noopener noreferrer"
												class="inline-flex min-w-0 items-center gap-1 break-all text-foreground underline underline-offset-2"
											>
												<span class="break-all">{instance.url}</span>
												<ExternalLinkIcon class="size-3 shrink-0" />
											</a>
										{/if}
										{#if portsText}
											<span class="break-all text-muted-foreground">{portsText}</span>
										{/if}
									</dd>
								</div>
							{/if}
						</dl>

						{#if instance.managed === true}
							<div class="grid grid-cols-2 gap-2 border-t border-border pt-2.5">
								<Button
									variant="outline"
									size="sm"
									class="min-h-11 w-full"
									disabled={isRowBusy || instance.state === 'running'}
									onclick={() => void triggerRowAction(instance, 'start')}
								>
									{#if pendingInstanceId === instance.id}
										<Spinner class="size-3" />
									{:else}
										<PlayIcon class="size-3" />
									{/if}
									<span>{t('actions.start')}</span>
								</Button>
								<Button
									variant="outline"
									size="sm"
									class="min-h-11 w-full"
									disabled={isRowBusy || instance.state === 'stopped'}
									onclick={() => void triggerRowAction(instance, 'stop')}
								>
									<SquareIcon class="size-3" />
									<span>{t('actions.stop')}</span>
								</Button>
								<Button
									variant="outline"
									size="sm"
									class="min-h-11 w-full"
									disabled={isRowBusy}
									onclick={() => void triggerRowAction(instance, 'restart')}
								>
									<RotateCwIcon class="size-3" />
									<span>{t('actions.restart')}</span>
								</Button>
								<Button
									variant="destructive"
									size="sm"
									class="min-h-11 w-full"
									disabled={isRowBusy}
									onclick={() => requestRemove(instance)}
								>
									<TrashIcon class="size-3" />
									<span>{t('actions.remove')}</span>
								</Button>
							</div>
						{:else}
							<div class="border-t border-border pt-2 text-[11px] text-muted-foreground">
								{t('instances.actions.readOnlyTooltip')}
							</div>
						{/if}
					</article>
				{/each}
			{/if}
		</div>
	{/if}
</Panel>

<RemoveInstanceDialog
	bind:open={removeDialogOpen}
	instance={removeTarget}
	onSubmitted={(job, target) => onJobStarted?.(job, target.name)}
/>
