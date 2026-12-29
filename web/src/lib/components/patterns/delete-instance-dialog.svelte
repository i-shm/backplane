<script lang="ts">
	import type { InstanceSummary } from '$lib/api/generated/types.gen';
	import * as AlertDialog from '$lib/components/ui/alert-dialog/index.js';
	import { t } from '$lib/i18n';

	let {
		open = $bindable(false),
		instance,
		pending = false,
		onConfirm
	}: {
		open?: boolean;
		instance: InstanceSummary | null;
		pending?: boolean;
		onConfirm: (target: InstanceSummary) => void;
	} = $props();

	function handleCancel() {
		open = false;
	}

	function handleConfirm() {
		const target = instance;
		open = false;
		if (target) {
			onConfirm(target);
		}
	}
</script>

{#if open && instance}
	<AlertDialog.Root bind:open>
		<AlertDialog.Content class="rounded-none border border-border ring-0 shadow-none">
			<AlertDialog.Header>
				<AlertDialog.Title class="text-sm font-semibold">
					{t('deleteDialog.title', { name: instance.name })}
				</AlertDialog.Title>
				<AlertDialog.Description class="text-xs text-muted-foreground">
					{t('deleteDialog.description', { nodeId: instance.node_id })}
				</AlertDialog.Description>
			</AlertDialog.Header>
			<AlertDialog.Footer>
				<AlertDialog.Cancel
					class="rounded-none shadow-none"
					disabled={pending}
					onclick={handleCancel}
				>
					{t('common.cancel')}
				</AlertDialog.Cancel>
				<AlertDialog.Action
					variant="destructive"
					class="rounded-none shadow-none"
					disabled={pending}
					onclick={handleConfirm}
				>
					{t('deleteDialog.confirm')}
				</AlertDialog.Action>
			</AlertDialog.Footer>
		</AlertDialog.Content>
	</AlertDialog.Root>
{/if}
