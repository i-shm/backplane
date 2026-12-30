<!-- Signal Backplane Instance Bus: dense bus-docked rows on desktop (TanStack Table + shadcn Table) and touch-friendly module strips on mobile, with attention-first ordering and live node-to-module signal trace. -->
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
	import XIcon from '@lucide/svelte/icons/x';
	import { toast } from 'svelte-sonner';
	import { createIdempotencyKey, formatApiError } from '$lib/api/client';
	import {
		getFleetQueryKey,
		postInstanceActionMutation
	} from '$lib/api/generated/@tanstack/svelte-query.gen';
	import type {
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
	import StatusLed from '$lib/components/app/status-led.svelte';
	import RemoveInstanceDialog from '$lib/components/patterns/remove-instance-dialog.svelte';
	import * as DropdownMenu from '$lib/components/ui/dropdown-menu/index.js';
	import {
		detectVersionDrift,
		extractPrimaryPort,
		formatHealthStatus,
		formatInstanceAction,
		formatInstanceProfile,
		formatInstanceState,
		formatJobStatus,
		formatNodeSlotNumber,
		formatNumber,
		formatPortMapping,
		formatRelativeTime,
		formatTimestamp,
		formatVersionDriftReason,
		isInstanceAttention,
		splitImageReference,
		type SemanticTone,
		type VersionDriftInfo
	} from '$lib/format';
	import { t } from '$lib/i18n';
	import { fleetUi } from '$lib/state/fleet-ui.svelte';

	let {
		instances,
		nodes,
		onJobStarted,
		onActiveInstanceChange
	}: {
		instances: InstanceSummary[];
		nodes: NodeSummary[];
		onJobStarted?: (job: JobSummary, instanceName: string) => void;
		onActiveInstanceChange?: (instance: InstanceSummary | null) => void;
	} = $props();

	const queryClient = useQueryClient();

	let stateFilter = $state<string>('all');
	let ownershipFilter = $state<string>('all');
	let pendingInstanceId = $state<string | null>(null);
	let removeTarget = $state<InstanceSummary | null>(null);
	let removeDialogOpen = $state(false);
	let hoveredInstanceId = $state<string | null>(null);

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
		const map = new Map<string, { node: NodeSummary; slot: string }>();
		nodes.forEach((node, idx) => {
			map.set(node.id, { node, slot: formatNodeSlotNumber(idx) });
		});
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

	function instanceLedTone(instance: InstanceSummary): { tone: SemanticTone; pulse: boolean } {
		switch (instance.state) {
			case 'running':
				return instance.health === 'unhealthy'
					? { tone: 'error', pulse: true }
					: { tone: 'ok', pulse: true };
			case 'degraded':
			case 'provisioning':
			case 'deleting':
				return { tone: 'warn', pulse: true };
			case 'failed':
				return { tone: 'error', pulse: false };
			case 'pending':
			case 'stopped':
				return { tone: 'muted', pulse: false };
		}
	}

	function hasAttention(instance: InstanceSummary): boolean {
		const hostStatus = nodeById.get(instance.node_id)?.node.status ?? null;
		const drift = driftById.get(instance.id) ?? null;
		return isInstanceAttention(instance, hostStatus, drift);
	}

	function isDangerInstance(instance: InstanceSummary): boolean {
		const hostStatus = nodeById.get(instance.node_id)?.node.status ?? null;
		return (
			instance.state === 'failed' ||
			instance.health === 'unhealthy' ||
			hostStatus === 'offline'
		);
	}

	// Filter + sort attention rows to top by default
	const filteredInstances = $derived.by(() => {
		const term = fleetUi.search.trim().toLowerCase();
		const selectedNode = fleetUi.selectedNodeId;

		const filtered = instances.filter((instance) => {
			if (selectedNode && instance.node_id !== selectedNode) {
				return false;
			}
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
			const nodeEntry = nodeById.get(instance.node_id);
			const nodeName = nodeEntry?.node.name ?? instance.node_id;
			const nodeSlot = nodeEntry ? `node ${nodeEntry.slot}` : '';
			const portsText = (instance.ports ?? []).map(formatPortMapping).join(' ');
			const haystack = [
				instance.name,
				instance.id,
				nodeName,
				nodeSlot,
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

		return filtered.slice().sort((a, b) => {
			const aAttn = hasAttention(a) ? 0 : 1;
			const bAttn = hasAttention(b) ? 0 : 1;
			if (aAttn !== bAttn) return aAttn - bAttn;
			const aDanger = isDangerInstance(a) ? 0 : 1;
			const bDanger = isDangerInstance(b) ? 0 : 1;
			if (aDanger !== bDanger) return aDanger - bDanger;
			return a.name.localeCompare(b.name);
		});
	});

	const activeTraceInstance = $derived.by((): InstanceSummary | null => {
		const targetId = fleetUi.focusedInstanceId ?? hoveredInstanceId;
		if (!targetId) return null;
		return filteredInstances.find((item) => item.id === targetId) ?? null;
	});

	$effect(() => {
		onActiveInstanceChange?.(activeTraceInstance);
	});

	const selectedNodeEntry = $derived(
		fleetUi.selectedNodeId ? (nodeById.get(fleetUi.selectedNodeId) ?? null) : null
	);

	const hasActiveFilters = $derived(
		fleetUi.search.trim().length > 0 ||
			fleetUi.selectedNodeId !== null ||
			stateFilter !== 'all' ||
			ownershipFilter !== 'all'
	);

	function clearFilters() {
		fleetUi.clearFilters();
		stateFilter = 'all';
		ownershipFilter = 'all';
	}

	function getBusRowClass(instance: InstanceSummary): string {
		const isLinked = activeTraceInstance?.id === instance.id;
		const danger = isDangerInstance(instance);
		const attn = hasAttention(instance);

		if (isLinked) {
			return 'bp-bus-row-linked bp-bus-row-selected';
		}
		if (danger) {
			return 'bp-bus-row-danger bg-destructive/5';
		}
		if (attn) {
			return 'bp-bus-row-attn bg-[var(--bp-warn-dim)]';
		}
		return '';
	}

	const columnHelper = createColumnHelper<BackplaneTableFeatures, InstanceSummary>();

	const columns = $derived([
		columnHelper.accessor('name', {
			header: t('instances.col.instance'),
			cell: (info) => renderSnippet(instanceNameCell, { instance: info.row.original })
		}),
		columnHelper.accessor((row) => nodeById.get(row.node_id)?.node.name ?? row.node_id, {
			id: 'node',
			header: t('instances.col.node'),
			cell: (info) => renderSnippet(instanceNodeCell, { nodeId: info.row.original.node_id })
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
		columnHelper.accessor('state', {
			header: t('instances.col.state'),
			cell: (info) => renderSnippet(instanceStateCell, { instance: info.row.original })
		}),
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
	{@const led = instanceLedTone(instance)}
	{@const attn = hasAttention(instance)}
	{@const danger = isDangerInstance(instance)}
	{@const isPinned = fleetUi.focusedInstanceId === instance.id}
	<div class="flex items-center gap-2">
		<!-- Bus port signal pin button: pins/unpins the signal line from host node to this module -->
		<button
			type="button"
			onclick={() => fleetUi.toggleInstanceFocus(instance.id)}
			aria-pressed={isPinned}
			aria-label={t('bus.traceSelectAria', { name: instance.name })}
			title={t('bus.traceSelectAria', { name: instance.name })}
			class="bp-transition flex size-6 shrink-0 items-center justify-center border outline-none focus-visible:ring-2 focus-visible:ring-ring {isPinned
				? 'border-primary bg-[var(--bp-signal-dim)]'
				: 'border-border bg-background hover:border-[var(--bp-border-strong)]'}"
		>
			<StatusLed tone={led.tone} pulse={led.pulse} size="sm" />
		</button>

		<div class="flex min-w-0 flex-col leading-tight">
			<div class="flex flex-wrap items-center gap-1.5">
				<a
					href={`/instances/${encodeURIComponent(instance.id)}`}
					class="bp-transition font-medium text-foreground underline-offset-2 hover:text-primary hover:underline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
				>
					{instance.name}
				</a>
				<StatusBadge kind="managed" value={Boolean(instance.managed)} />
				{#if attn}
					<span
						class="border px-1 py-0 font-mono text-[9px] font-semibold uppercase tracking-[0.06em] {danger
							? 'bp-status-error'
							: 'bp-status-warn'}"
					>
						{t('bus.attnTag')}
					</span>
				{/if}
			</div>
			<span class="truncate font-mono text-[10px] text-muted-foreground">{instance.id}</span>
		</div>
	</div>
{/snippet}

{#snippet instanceNodeCell({ nodeId }: { nodeId: string })}
	{@const entry = nodeById.get(nodeId)}
	{#if entry}
		<div class="flex flex-col gap-0.5 leading-tight">
			<div class="flex items-center gap-1.5">
				<span
					class="border border-border bg-background px-1 py-0 font-mono text-[9px] font-medium uppercase tracking-[0.06em] text-muted-foreground"
				>
					{t('bus.nodeSlot', { slot: entry.slot })}
				</span>
				<span class="truncate text-xs text-foreground">{entry.node.name}</span>
			</div>
			{#if entry.node.status !== 'online'}
				<StatusBadge kind="node" value={entry.node.status} class="w-fit" />
			{/if}
		</div>
	{:else}
		<span class="font-mono text-[11px] text-muted-foreground">{nodeId}</span>
	{/if}
{/snippet}

{#snippet instanceRuntimeCell({ instance }: { instance: InstanceSummary })}
	{@const parts = splitImageReference(instance.image)}
	{@const drift = driftById.get(instance.id) ?? null}
	{@const versionText = instance.version?.trim() || null}
	{@const showDesktopBadge = instance.profile === 'desktop' || instance.desktop_status != null}
	<div class="flex max-w-80 flex-col gap-1 leading-tight">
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
		<div class="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[10px] text-muted-foreground">
			<span class="max-w-44 truncate font-mono text-foreground/85" title={instance.image}>
				{parts.shortName}{#if parts.tag}{parts.tag.startsWith('@') ? parts.tag : `:${parts.tag}`}{/if}
			</span>
			<CopyDigest digest={instance.image_digest} />
			{#if instance.image_created_at}
				<span
					class="truncate font-mono tabular-nums"
					title={formatTimestamp(instance.image_created_at)}
				>
					{formatRelativeTime(instance.image_created_at)}
				</span>
			{/if}
		</div>
	</div>
{/snippet}

{#snippet instanceEndpointCell({ instance }: { instance: InstanceSummary })}
	{@const primaryPort = extractPrimaryPort(instance.ports)}
	{@const portsText =
		instance.ports && instance.ports.length > 0
			? instance.ports.map(formatPortMapping).join(', ')
			: null}
	<div class="flex max-w-52 flex-col gap-0.5 leading-tight">
		{#if primaryPort != null}
			<span
				class="w-fit border border-border bg-background px-1.5 py-0 font-mono text-[10px] tracking-[0.04em] text-foreground tabular-nums"
				title={portsText ?? undefined}
			>
				{t('bus.portTag', { port: primaryPort })}
			</span>
		{:else}
			<span class="font-mono text-[10px] text-muted-foreground">{t('bus.noPort')}</span>
		{/if}
		{#if instance.url}
			<a
				href={instance.url}
				target="_blank"
				rel="noopener noreferrer"
				class="bp-transition inline-flex items-center gap-1 truncate font-mono text-[10px] text-muted-foreground underline decoration-border underline-offset-2 hover:text-primary hover:decoration-primary"
				title={instance.url}
			>
				<span class="truncate">{instance.url}</span>
				<ExternalLinkIcon class="size-2.5 shrink-0" />
			</a>
		{:else if portsText}
			<span class="truncate font-mono text-[10px] text-muted-foreground" title={portsText}>
				{portsText}
			</span>
		{/if}
	</div>
{/snippet}

{#snippet instanceStateCell({ instance }: { instance: InstanceSummary })}
	<div class="flex flex-wrap items-center gap-1">
		<StatusBadge kind="instance" value={instance.state} />
		<StatusBadge kind="health" value={instance.health} />
	</div>
{/snippet}

{#snippet instanceUpdatedCell({ iso }: { iso: string })}
	<span class="font-mono text-[10px] text-muted-foreground tabular-nums" title={formatTimestamp(iso)}>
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
						variant="outline"
						size="xs"
						class="size-6 border-border bg-background p-0 hover:border-primary"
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
				class="w-40 rounded-none border border-border bg-popover ring-0 shadow-none"
			>
				<DropdownMenu.Item
					class="min-h-9 rounded-none font-mono text-[11px] md:min-h-0"
					disabled={isRowBusy || instance.state === 'running'}
					onSelect={() => void triggerRowAction(instance, 'start')}
				>
					<PlayIcon class="size-3" />
					<span>{t('actions.start')}</span>
				</DropdownMenu.Item>
				<DropdownMenu.Item
					class="min-h-9 rounded-none font-mono text-[11px] md:min-h-0"
					disabled={isRowBusy || instance.state === 'stopped'}
					onSelect={() => void triggerRowAction(instance, 'stop')}
				>
					<SquareIcon class="size-3" />
					<span>{t('actions.stop')}</span>
				</DropdownMenu.Item>
				<DropdownMenu.Item
					class="min-h-9 rounded-none font-mono text-[11px] md:min-h-0"
					disabled={isRowBusy}
					onSelect={() => void triggerRowAction(instance, 'restart')}
				>
					<RotateCwIcon class="size-3" />
					<span>{t('actions.restart')}</span>
				</DropdownMenu.Item>
				<DropdownMenu.Separator />
				<DropdownMenu.Item
					variant="destructive"
					class="min-h-9 rounded-none font-mono text-[11px] md:min-h-0"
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
			class="font-mono text-[10px] text-muted-foreground"
			title={t('instances.actions.readOnlyTooltip')}
		>
			RO
		</span>
	{/if}
{/snippet}

<Panel
	kicker={t('bus.instanceBusKicker')}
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
				<!-- Mobile search input (desktop uses Top Command Bar global search synced via fleetUi.search) -->
				<Input
					bind:value={fleetUi.search}
					type="search"
					placeholder={t('instances.filter.searchPlaceholder')}
					aria-label={t('instances.filter.searchAria')}
					class="min-h-9 w-full font-mono text-[11px] sm:col-span-2 md:hidden"
				/>

				{#if selectedNodeEntry}
					<Button
						variant="outline"
						size="xs"
						class="min-h-9 justify-between border-primary bg-[var(--bp-signal-dim)] font-mono text-[10px] bp-signal-text sm:col-span-2 md:min-h-0 md:h-7"
						onclick={() => (fleetUi.selectedNodeId = null)}
					>
						<span>
							{t('bus.nodeSlot', { slot: selectedNodeEntry.slot })} · {selectedNodeEntry.node.name}
						</span>
						<XIcon class="size-3" />
					</Button>
				{/if}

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

	<!-- Active Signal Bus Trace Line connecting Host Node Rail -> Instance Module -->
	{#if activeTraceInstance}
		{@const traceNode = nodeById.get(activeTraceInstance.node_id)}
		{@const tracePort = extractPrimaryPort(activeTraceInstance.ports)}
		{@const traceLed = instanceLedTone(activeTraceInstance)}
		<div
			class="flex flex-wrap items-center justify-between gap-2 border-b border-primary/50 bg-[var(--bp-signal-dim)] px-3 py-2 font-mono text-[11px]"
		>
			<div class="flex min-w-0 flex-1 flex-wrap items-center gap-2">
				<span class="bp-kicker bp-signal-text">{t('bus.traceLabel')}</span>
				<span class="inline-flex items-center gap-1.5 border border-primary/60 bg-background px-1.5 py-0.5 text-[10px] text-foreground">
					<StatusLed
						tone={traceNode?.node.status === 'offline' ? 'error' : 'ok'}
						pulse={traceNode?.node.status === 'online'}
						size="xs"
					/>
					<span>
						{traceNode
							? `${t('bus.nodeSlot', { slot: traceNode.slot })} · ${traceNode.node.name}`
							: activeTraceInstance.node_id}
					</span>
				</span>

				<!-- 1px signal bus connecting line -->
				<span aria-hidden="true" class="hidden min-w-8 flex-1 items-center gap-1 sm:flex">
					<span class="h-px flex-1 bg-primary"></span>
					<span class="size-1.5 shrink-0 bg-primary"></span>
					<span class="h-px flex-1 bg-primary"></span>
				</span>

				<span class="inline-flex items-center gap-1.5 border border-primary bg-background px-1.5 py-0.5 text-[10px] text-foreground">
					<StatusLed tone={traceLed.tone} pulse={traceLed.pulse} size="xs" />
					<span class="font-semibold">{activeTraceInstance.name}</span>
					{#if tracePort != null}
						<span class="text-muted-foreground">· {t('bus.portTag', { port: tracePort })}</span>
					{/if}
					<span class="text-muted-foreground">
						· {t('bus.profileTag', {
							profile: formatInstanceProfile(activeTraceInstance.profile).toUpperCase()
						})}
					</span>
				</span>
			</div>

			<div class="flex shrink-0 items-center gap-1.5">
				<Button
					variant="outline"
					size="xs"
					href={`/instances/${encodeURIComponent(activeTraceInstance.id)}`}
					class="border-primary/60 bg-background text-foreground hover:border-primary"
				>
					<span>{t('actions.viewDetails')}</span>
					<ArrowRightIcon class="size-3" />
				</Button>
				{#if fleetUi.focusedInstanceId === activeTraceInstance.id}
					<Button
						variant="ghost"
						size="xs"
						onclick={() => (fleetUi.focusedInstanceId = null)}
					>
						{t('bus.traceClear')}
					</Button>
				{/if}
			</div>
		</div>
	{/if}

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
		<!-- Desktop Instance Bus Table (md+) -->
		<div class="hidden md:block">
			<DataTable
				data={filteredInstances}
				{columns}
				getRowClass={getBusRowClass}
				onRowHover={(row) => (hoveredInstanceId = row ? row.id : null)}
			>
				{#snippet empty()}
					<div class="flex items-center justify-between gap-2 py-2">
						<span class="font-mono text-xs text-muted-foreground">
							{t('instances.empty.filtered')}
						</span>
						<Button variant="outline" size="sm" onclick={clearFilters}>
							{t('common.resetFilters')}
						</Button>
					</div>
				{/snippet}
			</DataTable>
		</div>

		<!-- Mobile Module Strips (< md) -->
		<div class="divide-y divide-border md:hidden">
			{#if filteredInstances.length === 0}
				<div class="flex flex-col gap-2.5 p-3">
					<span class="font-mono text-xs text-muted-foreground">
						{t('instances.empty.filtered')}
					</span>
					<Button variant="outline" size="sm" class="min-h-11 w-full" onclick={clearFilters}>
						{t('common.resetFilters')}
					</Button>
				</div>
			{:else}
				{#each filteredInstances as instance (instance.id)}
					{@const hostEntry = nodeById.get(instance.node_id)}
					{@const imageParts = splitImageReference(instance.image)}
					{@const drift = driftById.get(instance.id) ?? null}
					{@const versionText = instance.version?.trim() || null}
					{@const showDesktopBadge =
						instance.profile === 'desktop' || instance.desktop_status != null}
					{@const primaryPort = extractPrimaryPort(instance.ports)}
					{@const portsText =
						instance.ports && instance.ports.length > 0
							? instance.ports.map(formatPortMapping).join(', ')
							: null}
					{@const led = instanceLedTone(instance)}
					{@const attn = hasAttention(instance)}
					{@const danger = isDangerInstance(instance)}
					{@const isRowBusy =
						pendingInstanceId === instance.id ||
						actionMutation.isPending ||
						instance.state === 'deleting'}
					<article
						class="flex min-w-0 flex-col gap-2.5 p-3 {danger
							? 'bp-bus-row-danger bg-destructive/5'
							: attn
								? 'bp-bus-row-attn bg-[var(--bp-warn-dim)]'
								: ''}"
					>
						<div class="flex min-w-0 flex-col gap-1.5">
							<div class="flex min-w-0 items-start justify-between gap-2">
								<a
									href={`/instances/${encodeURIComponent(instance.id)}`}
									class="flex min-h-11 min-w-0 flex-1 items-start gap-2 pt-0.5 leading-snug outline-none focus-visible:ring-2 focus-visible:ring-ring"
								>
									<StatusLed tone={led.tone} pulse={led.pulse} size="sm" class="mt-1" />
									<div class="flex min-w-0 flex-1 flex-col">
										<span class="break-words text-xs font-semibold text-foreground">
											{instance.name}
										</span>
										<span class="break-all font-mono text-[10px] text-muted-foreground">
											{hostEntry
												? `${t('bus.nodeSlot', { slot: hostEntry.slot })} · ${hostEntry.node.name}`
												: instance.node_id}
											{#if primaryPort != null}
												· {t('bus.portTag', { port: primaryPort })}
											{/if}
										</span>
									</div>
								</a>
								<Button
									variant="outline"
									size="sm"
									href={`/instances/${encodeURIComponent(instance.id)}`}
									class="min-h-11 shrink-0 px-2.5 font-mono text-[11px]"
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
								<dt class="bp-kicker">{t('instances.card.version')}</dt>
								<dd
									class="truncate font-mono text-[11px] {versionText
										? 'text-foreground'
										: 'text-muted-foreground'}"
								>
									{versionText ?? t('runtime.versionUnknown')}
								</dd>
							</div>

							<div class="flex min-w-0 flex-col gap-0.5 tabular-nums">
								<dt class="bp-kicker">{t('instances.col.updated')}</dt>
								<dd
									class="truncate font-mono text-[11px] text-foreground"
									title={formatTimestamp(instance.updated_at)}
								>
									{formatRelativeTime(instance.updated_at)}
								</dd>
							</div>

							<div class="col-span-2 flex min-w-0 flex-col gap-0.5">
								<dt class="bp-kicker">{t('instances.col.image')}</dt>
								<dd class="break-all font-mono text-[11px] text-foreground" title={instance.image}>
									{imageParts.shortName}{#if imageParts.tag}{imageParts.tag.startsWith('@') ? imageParts.tag : `:${imageParts.tag}`}{/if}
								</dd>
							</div>

							<div class="col-span-2 flex min-w-0 flex-col gap-0.5">
								<dt class="bp-kicker">{t('instances.card.digest')}</dt>
								<dd class="min-w-0">
									<CopyDigest digest={instance.image_digest} />
								</dd>
							</div>

							{#if showDesktopBadge}
								<div class="col-span-2 flex min-w-0 flex-col gap-1">
									<dt class="bp-kicker">{t('instances.card.desktop')}</dt>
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
								<div
									class="col-span-2 border border-[var(--bp-warn-border)] bg-[var(--bp-warn-dim)] px-2 py-1.5 font-mono text-[11px] text-foreground"
								>
									{formatVersionDriftReason(drift)}
								</div>
							{/if}

							{#if instance.url || portsText}
								<div class="col-span-2 flex min-w-0 flex-col gap-0.5">
									<dt class="bp-kicker">{t('instances.col.endpoint')}</dt>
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
									class="min-h-11 w-full font-mono text-[11px]"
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
									class="min-h-11 w-full font-mono text-[11px]"
									disabled={isRowBusy || instance.state === 'stopped'}
									onclick={() => void triggerRowAction(instance, 'stop')}
								>
									<SquareIcon class="size-3" />
									<span>{t('actions.stop')}</span>
								</Button>
								<Button
									variant="outline"
									size="sm"
									class="min-h-11 w-full font-mono text-[11px]"
									disabled={isRowBusy}
									onclick={() => void triggerRowAction(instance, 'restart')}
								>
									<RotateCwIcon class="size-3" />
									<span>{t('actions.restart')}</span>
								</Button>
								<Button
									variant="destructive"
									size="sm"
									class="min-h-11 w-full font-mono text-[11px]"
									disabled={isRowBusy}
									onclick={() => requestRemove(instance)}
								>
									<TrashIcon class="size-3" />
									<span>{t('actions.remove')}</span>
								</Button>
							</div>
						{:else}
							<div class="border-t border-border pt-2 font-mono text-[10px] text-muted-foreground">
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
