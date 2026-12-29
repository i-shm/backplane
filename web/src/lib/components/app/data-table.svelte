<!-- Reusable dense table wrapper: TanStack Table v9 owns row/sort state; shadcn-svelte Table renders the markup. Callers own column definitions and empty-state snippets. -->
<script lang="ts" module>
	import {
		createSortedRowModel,
		rowSortingFeature,
		sortFns,
		tableFeatures
	} from '@tanstack/svelte-table';

	export const backplaneTableFeatures = tableFeatures({
		rowSortingFeature,
		sortedRowModel: createSortedRowModel(),
		sortFns
	});

	export type BackplaneTableFeatures = typeof backplaneTableFeatures;
</script>

<script lang="ts" generics="TData extends RowData">
	import {
		createTable,
		FlexRender,
		type ColumnDef,
		type RowData,
		type SortingState,
		type Updater
	} from '@tanstack/svelte-table';
	import ArrowDownIcon from '@lucide/svelte/icons/arrow-down';
	import ArrowUpIcon from '@lucide/svelte/icons/arrow-up';
	import ArrowUpDownIcon from '@lucide/svelte/icons/arrow-up-down';
	import * as Table from '$lib/components/ui/table/index.js';
	import { t } from '$lib/i18n';
	import { cn } from '$lib/utils.js';
	import type { Snippet } from 'svelte';

	let {
		data,
		columns,
		initialSorting = [],
		empty,
		class: className
	}: {
		data: ReadonlyArray<TData>;
		// eslint-disable-next-line @typescript-eslint/no-explicit-any
		columns: ReadonlyArray<ColumnDef<BackplaneTableFeatures, TData, any>>;
		initialSorting?: SortingState;
		empty?: Snippet;
		class?: string;
	} = $props();

	// svelte-ignore state_referenced_locally
	let sorting = $state<SortingState>(initialSorting);

	const table = createTable({
		features: backplaneTableFeatures,
		get data() {
			return data;
		},
		get columns() {
			return columns;
		},
		state: {
			get sorting() {
				return sorting;
			}
		},
		onSortingChange: (updater: Updater<SortingState>) => {
			sorting = typeof updater === 'function' ? updater(sorting) : updater;
		}
	});

	const rows = $derived(table.getRowModel().rows);
</script>

<div class={cn('w-full overflow-x-auto', className)}>
	<Table.Root class="w-full border-collapse text-xs">
		<Table.Header>
			{#each table.getHeaderGroups() as headerGroup (headerGroup.id)}
				<Table.Row class="border-b border-border bg-muted/40 hover:bg-muted/40">
					{#each headerGroup.headers as header (header.id)}
						{@const canSort = !header.isPlaceholder && header.column.getCanSort()}
						{@const sorted = canSort ? header.column.getIsSorted() : false}
						<Table.Head
							colspan={header.colSpan}
							class="h-8 px-2.5 text-[11px] font-medium tracking-normal text-muted-foreground"
						>
							{#if !header.isPlaceholder}
								{#if canSort}
									<button
										type="button"
										class="inline-flex items-center gap-1 text-left font-medium text-muted-foreground transition-colors hover:text-foreground focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
										onclick={(e) => header.column.getToggleSortingHandler()?.(e)}
									>
										<FlexRender {header} />
										{#if sorted === 'asc'}
											<ArrowUpIcon class="size-3 text-foreground" />
										{:else if sorted === 'desc'}
											<ArrowDownIcon class="size-3 text-foreground" />
										{:else}
											<ArrowUpDownIcon class="size-3 opacity-40" />
										{/if}
									</button>
								{:else}
									<FlexRender {header} />
								{/if}
							{/if}
						</Table.Head>
					{/each}
				</Table.Row>
			{/each}
		</Table.Header>
		<Table.Body>
			{#if rows.length === 0}
				<Table.Row class="hover:bg-transparent">
					<Table.Cell colspan={Math.max(columns.length, 1)} class="p-4">
						{#if empty}
							{@render empty()}
						{:else}
							<span class="text-xs text-muted-foreground">{t('common.noRecords')}</span>
						{/if}
					</Table.Cell>
				</Table.Row>
			{:else}
				{#each rows as row (row.id)}
					<Table.Row class="h-8 border-b border-border last:border-b-0">
						{#each row.getAllCells() as cell (cell.id)}
							<Table.Cell class="px-2.5 py-1.5 text-xs tabular-nums">
								<FlexRender {cell} />
							</Table.Cell>
						{/each}
					</Table.Row>
				{/each}
			{/if}
		</Table.Body>
	</Table.Root>
</div>
