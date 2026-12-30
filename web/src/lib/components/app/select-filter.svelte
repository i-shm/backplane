<script lang="ts">
	import * as Select from '$lib/components/ui/select/index.js';
	import { t } from '$lib/i18n';
	import { cn } from '$lib/utils.js';

	export interface SelectOption {
		value: string;
		label: string;
	}

	let {
		value = $bindable('all'),
		options,
		placeholder,
		ariaLabel,
		class: className
	}: {
		value?: string;
		options: ReadonlyArray<SelectOption>;
		placeholder?: string;
		ariaLabel: string;
		class?: string;
	} = $props();

	const selectedLabel = $derived(
		options.find((opt) => opt.value === value)?.label ?? placeholder ?? t('common.select')
	);
</script>

<Select.Root type="single" bind:value>
	<Select.Trigger
		aria-label={ariaLabel}
		class={cn(
			'bp-transition h-9 w-full min-w-0 rounded-none border-border bg-background font-mono text-[11px] text-foreground shadow-none focus-visible:border-primary md:h-7 md:w-auto md:min-w-32',
			className
		)}
	>
		<span class="truncate">{selectedLabel}</span>
	</Select.Trigger>
	<Select.Content
		class="max-w-[calc(100vw-1rem)] rounded-none border border-border bg-popover ring-0 shadow-none"
	>
		{#each options as option (option.value)}
			<Select.Item
				value={option.value}
				label={option.label}
				class="min-h-10 rounded-none font-mono text-[11px] md:min-h-0"
			>
				{option.label}
			</Select.Item>
		{/each}
	</Select.Content>
</Select.Root>
