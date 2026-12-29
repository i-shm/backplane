<script lang="ts">
	import type { Snippet } from 'svelte';

	export interface MetadataItem {
		label: string;
		value?: string | number | null;
		mono?: boolean;
		href?: string | null;
		render?: Snippet;
	}

	let {
		items
	}: {
		items: ReadonlyArray<MetadataItem>;
	} = $props();
</script>

<dl
	class="grid min-w-0 grid-cols-1 divide-y divide-border border border-border sm:grid-cols-2 sm:divide-y-0"
>
	{#each items as item, idx (item.label)}
		<div
			class="flex min-w-0 flex-col gap-0.5 px-3 py-2 {idx % 2 === 0
				? 'sm:border-r sm:border-border'
				: ''} {idx >= 2 ? 'sm:border-t sm:border-border' : ''}"
		>
			<dt class="text-[11px] font-medium text-muted-foreground">{item.label}</dt>
			<dd class="min-w-0 break-all text-xs text-foreground {item.mono ? 'font-mono' : ''} tabular-nums">
				{#if item.render}
					{@render item.render()}
				{:else if item.href}
					<a
						href={item.href}
						target="_blank"
						rel="noopener noreferrer"
						class="underline underline-offset-2 hover:text-muted-foreground"
					>
						{item.value ?? item.href}
					</a>
				{:else}
					{item.value ?? '—'}
				{/if}
			</dd>
		</div>
	{/each}
</dl>
