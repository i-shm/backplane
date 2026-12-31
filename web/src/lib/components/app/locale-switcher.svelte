<script lang="ts">
	import GlobeIcon from '@lucide/svelte/icons/globe';
	import * as Select from '$lib/components/ui/select/index.js';
	import { isLocale, locale, setLocale, t, type Locale } from '$lib/i18n';
	import { cn } from '$lib/utils.js';

	let {
		compact = false,
		class: className
	}: {
		compact?: boolean;
		class?: string;
	} = $props();

	const options: ReadonlyArray<{ value: Locale; label: string; short: string }> = [
		{ value: 'en', label: 'English', short: 'EN' },
		{ value: 'zh-CN', label: '简体中文', short: '中' }
	];

	const currentOption = $derived(
		options.find((opt) => opt.value === locale.current) ?? {
			value: 'en' as Locale,
			label: 'English',
			short: 'EN'
		}
	);

	function handleChange(next: string) {
		if (isLocale(next)) {
			setLocale(next);
		}
	}
</script>

<Select.Root type="single" value={locale.current} onValueChange={handleChange}>
	<Select.Trigger
		aria-label={t('shell.languageSwitcher')}
		class={cn(
			compact
				? 'bp-transition h-7 min-w-0 justify-center gap-1 rounded-none border-border bg-background px-2 text-xs font-medium shadow-none'
				: 'bp-transition h-7 min-w-0 max-w-full rounded-none border-border bg-background px-2 text-xs font-medium shadow-none sm:min-w-26',
			className
		)}
	>
		<span class="inline-flex min-w-0 items-center gap-1.5 truncate">
			{#if !compact}
				<GlobeIcon class="size-3.5 shrink-0 text-muted-foreground" />
			{/if}
			<span class="truncate">{compact ? currentOption.short : currentOption.label}</span>
		</span>
	</Select.Trigger>
	<Select.Content
		align="end"
		class="min-w-28 max-w-[calc(100vw-1rem)] rounded-none border border-border bg-popover ring-0 shadow-none"
	>
		{#each options as option (option.value)}
			<Select.Item
				value={option.value}
				label={option.label}
				class="min-h-9 rounded-none text-xs sm:min-h-0"
			>
				{option.label}
			</Select.Item>
		{/each}
	</Select.Content>
</Select.Root>
