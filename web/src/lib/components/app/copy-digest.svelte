<script lang="ts">
	import CheckIcon from '@lucide/svelte/icons/check';
	import CopyIcon from '@lucide/svelte/icons/copy';
	import { toast } from 'svelte-sonner';
	import Button from '$lib/components/app/button.svelte';
	import { formatShortDigest } from '$lib/format';
	import { t } from '$lib/i18n';
	import { cn } from '$lib/utils.js';

	let {
		digest,
		showFull = false,
		class: className
	}: {
		digest: string | null | undefined;
		showFull?: boolean;
		class?: string;
	} = $props();

	const fullDigest = $derived(digest?.trim() || null);
	const shortDigest = $derived(formatShortDigest(fullDigest));
	let copied = $state(false);
	let resetTimer: ReturnType<typeof setTimeout> | null = null;

	$effect(() => {
		return () => {
			if (resetTimer !== null) {
				clearTimeout(resetTimer);
			}
		};
	});

	async function copyDigest(event: MouseEvent) {
		event.stopPropagation();
		if (!fullDigest) return;
		try {
			if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
				await navigator.clipboard.writeText(fullDigest);
				copied = true;
				toast.success(t('toast.digestCopied'));
				if (resetTimer !== null) clearTimeout(resetTimer);
				resetTimer = setTimeout(() => {
					copied = false;
					resetTimer = null;
				}, 1500);
			} else {
				toast.error(t('toast.digestCopyFailed'));
			}
		} catch {
			toast.error(t('toast.digestCopyFailed'));
		}
	}
</script>

{#if fullDigest && shortDigest}
	<span
		class={cn(
			'inline-flex min-w-0 max-w-full items-center gap-1 border border-border bg-background/80 pl-1.5 pr-0.5',
			className
		)}
	>
		<span
			class={cn(
				'font-mono text-[10px] tracking-[0.02em] text-muted-foreground tabular-nums',
				showFull ? 'break-all text-foreground' : 'truncate'
			)}
			title={fullDigest}
		>
			{showFull ? fullDigest : shortDigest}
		</span>
		<Button
			type="button"
			variant="ghost"
			size="icon-xs"
			class="size-5 shrink-0 text-muted-foreground hover:text-primary"
			aria-label={copied ? t('runtime.copiedDigestAria') : t('runtime.copyDigestAria')}
			title={copied ? t('common.copied') : t('runtime.copyDigestAria')}
			onclick={copyDigest}
		>
			{#if copied}
				<CheckIcon class="size-2.5 bp-signal-text" />
			{:else}
				<CopyIcon class="size-2.5" />
			{/if}
		</Button>
	</span>
{:else}
	<span class={cn('font-mono text-[10px] text-muted-foreground', className)}>
		{t('runtime.digestUnknown')}
	</span>
{/if}
