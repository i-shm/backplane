<script lang="ts">
	import {
		Button as UiButton,
		type ButtonProps
	} from '$lib/components/ui/button/index.js';
	import { cn } from '$lib/utils.js';

	let {
		ref = $bindable(null),
		class: className,
		children,
		...restProps
	}: ButtonProps = $props();
</script>

<UiButton
	bind:ref
	class={cn('bp-transition rounded-none font-medium shadow-none', className)}
	{...restProps}
>
	{@render children?.()}
</UiButton>
