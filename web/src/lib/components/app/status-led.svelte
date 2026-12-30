<script lang="ts">
	import type { SemanticTone } from '$lib/format';
	import { cn } from '$lib/utils.js';

	let {
		tone = 'muted',
		pulse = false,
		size = 'sm',
		title,
		class: className
	}: {
		tone?: SemanticTone;
		pulse?: boolean;
		size?: 'xs' | 'sm' | 'md';
		title?: string;
		class?: string;
	} = $props();

	const toneClass = $derived.by(() => {
		switch (tone) {
			case 'ok':
				return 'bp-led-ok';
			case 'warn':
				return 'bp-led-warn';
			case 'error':
				return 'bp-led-error';
			case 'cyan':
				return 'bp-led-cyan';
			case 'muted':
				return 'bp-led-muted';
		}
	});

	const sizeClass = $derived.by(() => {
		switch (size) {
			case 'xs':
				return 'size-1.5';
			case 'sm':
				return 'size-2';
			case 'md':
				return 'size-2.5';
		}
	});
</script>

<span
	aria-hidden="true"
	{title}
	class={cn(
		'inline-block shrink-0 rounded-[1px]',
		sizeClass,
		toneClass,
		pulse ? 'bp-led-pulse' : '',
		className
	)}
></span>
