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
		getRowClass,
		onRowHover,
		empty,
		class: className
	}: {
		data: ReadonlyArray<TData>;
		// eslint-disable-next-line @typescript-eslint/no-explicit-any
		columns: ReadonlyArray<ColumnDef<BackplaneTableFeatures, TData, any>>;
		initialSorting?: SortingState;
		getRowClass?: (row: TData) => string;
		onRowHover?: (row: TData | null) => void;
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
				<Table.Row class="border-b border-border bg-background/70 hover:bg-background/70">
					{#each headerGroup.headers as header (header.id)}
						{@const canSort = !header.isPlaceholder && header.column.getCanSort()}
						{@const sorted = canSort ? header.column.getIsSorted() : false}
						<Table.Head
							colspan={header.colSpan}
							class="h-8 px-2.5 font-mono text-[10px] font-medium uppercase tracking-[0.06em] text-muted-foreground"
						>
							{#if !header.isPlaceholder}
								{#if canSort}
									<button
										type="button"
										class="bp-transition inline-flex items-center gap-1 text-left font-mono text-[10px] font-medium uppercase tracking-[0.06em] text-muted-foreground hover:text-foreground focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
										onclick={(e) => header.column.getToggleSortingHandler()?.(e)}
									>
										<FlexRender {header} />
										{#if sorted === 'asc'}
											<ArrowUpIcon class="size-3 bp-signal-text" />
										{:else if sorted === 'desc'}
											<ArrowDownIcon class="size-3 bp-signal-text" />
										{:else}
											<ArrowUpDownIcon class="size-2.5 opacity-40" />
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
							<span class="font-mono text-xs text-muted-foreground">{t('common.noRecords')}</span>
						{/if}
					</Table.Cell>
				</Table.Row>
			{:else}
				{#each rows as row (row.id)}
					<Table.Row
						class={cn(
							'bp-transition h-10 border-b border-border last:border-b-0 hover:bg-accent/55',
							getRowClass ? getRowClass(row.original) : ''
						)}
						onmouseenter={() => onRowHover?.(row.original)}
						onmouseleave={() => onRowHover?.(null)}
					>
						{#each row.getAllCells() as cell (cell.id)}
							<Table.Cell class="px-2.5 py-2 text-xs tabular-nums">
								<FlexRender {cell} />
							</Table.Cell>
						{/each}
					</Table.Row>
				{/each}
			{/if}
		</Table.Body>
	</Table.Root>
</div>
