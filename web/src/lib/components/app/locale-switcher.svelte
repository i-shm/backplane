<script lang="ts">
	import GlobeIcon from '@lucide/svelte/icons/globe';
	import * as Select from '$lib/components/ui/select/index.js';
	import { isLocale, locale, setLocale, t, type Locale } from '$lib/i18n';
	import { cn } from '$lib/utils.js';

	let { class: className }: { class?: string } = $props();

	const options: ReadonlyArray<{ value: Locale; label: string }> = [
		{ value: 'en', label: 'English' },
		{ value: 'zh-CN', label: '简体中文' }
	];

	const currentLabel = $derived(
		options.find((opt) => opt.value === locale.current)?.label ?? 'English'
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
			'h-9 min-w-0 max-w-full rounded-none bg-background px-2 text-xs shadow-none md:h-7 md:min-w-28',
			className
		)}
	>
		<span class="inline-flex min-w-0 items-center gap-1.5 truncate">
			<GlobeIcon class="size-3 shrink-0 text-muted-foreground" />
			<span class="truncate">{currentLabel}</span>
		</span>
	</Select.Trigger>
	<Select.Content
		align="end"
		class="min-w-28 max-w-[calc(100vw-1rem)] rounded-none border border-border ring-0 shadow-none"
	>
		{#each options as option (option.value)}
			<Select.Item
				value={option.value}
				label={option.label}
				class="min-h-10 rounded-none text-xs md:min-h-0"
			>
				{option.label}
			</Select.Item>
		{/each}
	</Select.Content>
</Select.Root>
