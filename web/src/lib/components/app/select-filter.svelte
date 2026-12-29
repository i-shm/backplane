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
		class={cn('h-7 min-w-32 rounded-none bg-background text-xs shadow-none', className)}
	>
		<span class="truncate">{selectedLabel}</span>
	</Select.Trigger>
	<Select.Content class="rounded-none shadow-none">
		{#each options as option (option.value)}
			<Select.Item value={option.value} label={option.label} class="rounded-none text-xs">
				{option.label}
			</Select.Item>
		{/each}
	</Select.Content>
</Select.Root>
