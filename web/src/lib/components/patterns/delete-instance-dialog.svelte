<script lang="ts">
	import type { InstanceSummary } from '$lib/api/generated/types.gen';
	import * as AlertDialog from '$lib/components/ui/alert-dialog/index.js';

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
					Delete managed instance "{instance.name}"?
				</AlertDialog.Title>
				<AlertDialog.Description class="text-xs text-muted-foreground">
					This enqueues a <span class="font-mono text-foreground">delete_instance</span> job to stop
					and remove the Backplane-managed container on node
					<span class="font-mono text-foreground">{instance.node_id}</span>. Only containers
					carrying <span class="font-mono text-foreground">backplane.managed=true</span> and matching
					this instance ID can be deleted.
				</AlertDialog.Description>
			</AlertDialog.Header>
			<AlertDialog.Footer>
				<AlertDialog.Cancel
					class="rounded-none shadow-none"
					disabled={pending}
					onclick={handleCancel}
				>
					Cancel
				</AlertDialog.Cancel>
				<AlertDialog.Action
					variant="destructive"
					class="rounded-none shadow-none"
					disabled={pending}
					onclick={handleConfirm}
				>
					Delete Instance
				</AlertDialog.Action>
			</AlertDialog.Footer>
		</AlertDialog.Content>
	</AlertDialog.Root>
{/if}
