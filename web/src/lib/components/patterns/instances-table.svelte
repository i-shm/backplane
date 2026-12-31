<!-- Read-only fleet instances list: desktop table and compact mobile cards sorted by node then instance name. -->
<script lang="ts">
	import BoxIcon from '@lucide/svelte/icons/box';
	import type { InstanceSummary, NodeSummary } from '$lib/api/generated/types.gen';
	import Badge from '$lib/components/app/badge.svelte';
	import EmptyState from '$lib/components/app/empty-state.svelte';
	import StatusBadge from '$lib/components/app/status-badge.svelte';
	import * as Table from '$lib/components/ui/table/index.js';
	import {
		formatInstanceProfile,
		formatNumber,
		formatRelativeTime,
		formatTimestamp,
		splitImageReference
	} from '$lib/format';
	import { t } from '$lib/i18n';

	let {
		instances,
		nodes
	}: {
		instances: InstanceSummary[];
		nodes: NodeSummary[];
	} = $props();

	const nodeNameById = $derived.by(() => {
		const map = new Map<string, string>();
		for (const node of nodes) {
			map.set(node.id, node.name);
		}
		return map;
	});

	const sortedInstances = $derived.by(() => {
		return instances.slice().sort((a, b) => {
			const aNode = nodeNameById.get(a.node_id) ?? a.node_id;
			const bNode = nodeNameById.get(b.node_id) ?? b.node_id;
			const nodeCmp = aNode.localeCompare(bNode);
			if (nodeCmp !== 0) return nodeCmp;
			return a.name.localeCompare(b.name);
		});
	});

	function formatShortImage(image: string): string {
		const withoutDigest = image.trim().split('@')[0] ?? image.trim();
		const parts = splitImageReference(withoutDigest);
		return parts.tag ? `${parts.shortName}:${parts.tag}` : parts.shortName;
	}
</script>

<section class="flex min-w-0 flex-col gap-2.5">
	<div class="flex items-baseline gap-2">
		<h2 class="text-sm font-medium text-foreground">{t('instances.heading')}</h2>
		<span class="text-xs text-muted-foreground tabular-nums">
			{formatNumber(instances.length)}
		</span>
	</div>

	{#if instances.length === 0}
		<EmptyState title={t('instances.empty.title')} description={t('instances.empty.description')}>
			{#snippet icon()}
				<BoxIcon />
			{/snippet}
		</EmptyState>
	{:else}
		<!-- Desktop table (md+) -->
		<div class="hidden border border-border bg-card md:block">
			<Table.Root class="w-full border-collapse text-xs">
				<Table.Header>
					<Table.Row class="border-b border-border bg-muted/40 hover:bg-muted/40">
						<Table.Head class="h-8 px-3 text-[11px] font-medium text-muted-foreground">
							{t('instances.col.instance')}
						</Table.Head>
						<Table.Head class="h-8 px-3 text-[11px] font-medium text-muted-foreground">
							{t('instances.col.node')}
						</Table.Head>
						<Table.Head class="h-8 px-3 text-[11px] font-medium text-muted-foreground">
							{t('instances.col.status')}
						</Table.Head>
						<Table.Head class="h-8 px-3 text-[11px] font-medium text-muted-foreground">
							{t('instances.col.profile')}
						</Table.Head>
						<Table.Head class="h-8 px-3 text-[11px] font-medium text-muted-foreground">
							{t('instances.col.imageShort')}
						</Table.Head>
						<Table.Head class="h-8 px-3 text-right text-[11px] font-medium text-muted-foreground">
							{t('instances.col.updated')}
						</Table.Head>
					</Table.Row>
				</Table.Header>
				<Table.Body>
					{#each sortedInstances as instance (instance.id)}
						{@const nodeName = nodeNameById.get(instance.node_id) ?? instance.node_id}
						<Table.Row class="h-9 border-b border-border last:border-b-0 hover:bg-muted/35">
							<Table.Cell class="px-3 py-1.5">
								<div class="flex items-center gap-1.5">
									<a
										href={`/instances/${encodeURIComponent(instance.id)}`}
										class="font-medium text-foreground underline-offset-2 outline-none hover:underline focus-visible:ring-2 focus-visible:ring-ring"
									>
										{instance.name}
									</a>
									{#if !instance.managed}
										<Badge
											variant="outline"
											class="h-4 border-border bg-muted px-1 font-sans text-[10px] font-normal text-muted-foreground"
										>
											{t('status.ownership.discovered')}
										</Badge>
									{/if}
								</div>
							</Table.Cell>
							<Table.Cell class="px-3 py-1.5">
								<a
									href={`/nodes/${encodeURIComponent(instance.node_id)}`}
									class="text-foreground underline-offset-2 outline-none hover:underline focus-visible:ring-2 focus-visible:ring-ring"
								>
									{nodeName}
								</a>
							</Table.Cell>
							<Table.Cell class="px-3 py-1.5">
								<div class="flex items-center gap-1.5">
									<StatusBadge kind="instance" value={instance.state} />
									<StatusBadge kind="health" value={instance.health} />
								</div>
							</Table.Cell>
							<Table.Cell class="px-3 py-1.5 text-foreground">
								{formatInstanceProfile(instance.profile)}
							</Table.Cell>
							<Table.Cell class="px-3 py-1.5">
								<span
									class="block max-w-60 truncate font-mono text-xs text-muted-foreground"
									title={instance.image}
								>
									{formatShortImage(instance.image)}
								</span>
							</Table.Cell>
							<Table.Cell class="px-3 py-1.5 text-right">
								<span
									class="text-xs text-muted-foreground tabular-nums"
									title={formatTimestamp(instance.updated_at)}
								>
									{formatRelativeTime(instance.updated_at)}
								</span>
							</Table.Cell>
						</Table.Row>
					{/each}
				</Table.Body>
			</Table.Root>
		</div>

		<!-- Mobile stacked compact cards (< md) -->
		<div class="divide-y divide-border border border-border bg-card md:hidden">
			{#each sortedInstances as instance (instance.id)}
				{@const nodeName = nodeNameById.get(instance.node_id) ?? instance.node_id}
				<div class="flex min-w-0 flex-col gap-2 p-3">
					<div class="flex min-w-0 items-start justify-between gap-2">
						<div class="flex min-w-0 flex-wrap items-center gap-1.5">
							<a
								href={`/instances/${encodeURIComponent(instance.id)}`}
								class="truncate text-sm font-medium text-foreground underline-offset-2 outline-none hover:underline focus-visible:ring-2 focus-visible:ring-ring"
							>
								{instance.name}
							</a>
							{#if !instance.managed}
								<Badge
									variant="outline"
									class="h-4 border-border bg-muted px-1 font-sans text-[10px] font-normal text-muted-foreground"
								>
									{t('status.ownership.discovered')}
								</Badge>
							{/if}
						</div>
						<div class="flex shrink-0 flex-wrap items-center justify-end gap-1">
							<StatusBadge kind="instance" value={instance.state} />
							<StatusBadge kind="health" value={instance.health} />
						</div>
					</div>

					<div class="flex min-w-0 flex-wrap items-center justify-between gap-x-3 gap-y-1 text-xs text-muted-foreground">
						<a
							href={`/nodes/${encodeURIComponent(instance.node_id)}`}
							class="truncate text-foreground underline-offset-2 outline-none hover:underline focus-visible:ring-2 focus-visible:ring-ring"
						>
							{nodeName}
						</a>
						<span class="shrink-0 tabular-nums" title={formatTimestamp(instance.updated_at)}>
							{formatRelativeTime(instance.updated_at)}
						</span>
					</div>

					<div class="flex min-w-0 items-center gap-2 text-xs text-muted-foreground">
						<span class="shrink-0 text-foreground">
							{formatInstanceProfile(instance.profile)}
						</span>
						<span aria-hidden="true">·</span>
						<span class="min-w-0 truncate font-mono text-xs" title={instance.image}>
							{formatShortImage(instance.image)}
						</span>
					</div>
				</div>
			{/each}
		</div>
	{/if}
</section>
