<script lang="ts">
	import { createMutation, useQueryClient } from '@tanstack/svelte-query';
	import AlertCircleIcon from '@lucide/svelte/icons/alert-circle';
	import PlusIcon from '@lucide/svelte/icons/plus';
	import * as Formsnap from 'formsnap';
	import { toast } from 'svelte-sonner';
	import { defaults, superForm } from 'sveltekit-superforms';
	import { zod4Client } from 'sveltekit-superforms/adapters';
	import {
		createIdempotencyKey,
		formatApiError,
		type FormattedApiError
	} from '$lib/api/client';
	import {
		getFleetQueryKey,
		postInstanceMutation
	} from '$lib/api/generated/@tanstack/svelte-query.gen';
	import type {
		CreateInstanceResponse,
		NodeSummary
	} from '$lib/api/generated/types.gen';
	import Alert from '$lib/components/app/alert.svelte';
	import Button from '$lib/components/app/button.svelte';
	import Input from '$lib/components/app/input.svelte';
	import Spinner from '$lib/components/app/spinner.svelte';
	import Textarea from '$lib/components/app/textarea.svelte';
	import * as Dialog from '$lib/components/ui/dialog/index.js';
	import * as Field from '$lib/components/ui/field/index.js';
	import * as Select from '$lib/components/ui/select/index.js';
	import { Switch } from '$lib/components/ui/switch/index.js';
	import {
		buildCreateInstanceRequest,
		createDefaultInstanceForm,
		createInstanceSchema
	} from '$lib/forms/create-instance';

	let {
		open = $bindable(false),
		nodes,
		onCreated
	}: {
		open?: boolean;
		nodes: NodeSummary[];
		onCreated?: (response: CreateInstanceResponse) => void;
	} = $props();

	const queryClient = useQueryClient();

	let apiError = $state<FormattedApiError | null>(null);
	let lastSubmittedFingerprint = $state<string | null>(null);
	let currentIdempotencyKey = $state<string>(createIdempotencyKey('web-create'));

	function pickDefaultNodeId(): string {
		const online = nodes.find((n) => n.status === 'online');
		return online?.id ?? nodes[0]?.id ?? '';
	}

	const createInstanceMutation = createMutation(() => ({
		...postInstanceMutation()
	}));

	const form = superForm(
		defaults(createDefaultInstanceForm(''), zod4Client(createInstanceSchema), {
			id: 'create-instance'
		}),
		{
			SPA: true,
			validators: zod4Client(createInstanceSchema),
			validationMethod: 'auto',
			applyAction: false,
			invalidateAll: false,
			resetForm: false,
			onUpdate: async ({ form: updatedForm, cancel }) => {
				if (!updatedForm.valid) {
					return;
				}

				// Take full control after client validation so Superforms does not overwrite
				// our post-mutation reset or preserve/clear behavior.
				cancel();
				apiError = null;

				const body = buildCreateInstanceRequest(updatedForm.data);
				const fingerprint = JSON.stringify(body);
				if (fingerprint !== lastSubmittedFingerprint) {
					currentIdempotencyKey = createIdempotencyKey('web-create');
					lastSubmittedFingerprint = fingerprint;
				}

				try {
					const response = await createInstanceMutation.mutateAsync({
						body,
						headers: {
							'Idempotency-Key': currentIdempotencyKey
						}
					});

					toast.success(`Queued instance "${response.instance.name}"`, {
						description: `Job ${response.job.id} (${response.job.status})`
					});

					// Reset form state and rotate idempotency key for the next creation.
					lastSubmittedFingerprint = null;
					currentIdempotencyKey = createIdempotencyKey('web-create');
					apiError = null;
					form.reset({ data: createDefaultInstanceForm(pickDefaultNodeId()) });
					open = false;

					void queryClient.invalidateQueries({ queryKey: getFleetQueryKey() });
					onCreated?.(response);
				} catch (error) {
					const formatted = formatApiError(error);
					apiError = formatted;
					toast.error(
						formatted.code
							? `Failed to create instance (${formatted.code})`
							: 'Failed to create instance',
						{
							description: formatted.message
						}
					);
				}
			}
		}
	);

	const { form: formData, errors: formErrors, enhance } = form;

	const isSubmitting = $derived(createInstanceMutation.isPending);

	const selectedNode = $derived(
		nodes.find((n) => n.id === $formData.node_id) ?? null
	);

	const selectedNodeLabel = $derived(
		selectedNode
			? `${selectedNode.name} (${selectedNode.status})`
			: nodes.length === 0
				? 'No registered nodes'
				: 'Select target node'
	);

	$effect(() => {
		if (!open) return;
		const hasValidNode = nodes.some((n) => n.id === $formData.node_id);
		if (!hasValidNode) {
			const fallback = pickDefaultNodeId();
			if (fallback) {
				form.form.update((prev) => ({ ...prev, node_id: fallback }), { taint: false });
			}
		}
	});
</script>

<Dialog.Root bind:open>
	<Dialog.Content
		class="max-h-[90vh] overflow-y-auto rounded-none border border-border p-4 ring-0 shadow-none sm:max-w-lg"
	>
		<Dialog.Header class="border-b border-border pb-2.5">
			<Dialog.Title class="text-sm font-semibold tracking-tight">
				Create Managed Instance
			</Dialog.Title>
			<Dialog.Description class="text-[11px] text-muted-foreground">
				Enqueue a <span class="font-mono">create_instance</span> job on a registered node. The
				container is labeled <span class="font-mono">backplane.managed=true</span> and bound on
				<span class="font-mono">127.0.0.1:&lt;host_port&gt; -&gt; 9120/tcp</span>.
			</Dialog.Description>
		</Dialog.Header>

		<form method="POST" use:enhance novalidate class="flex flex-col gap-3">
			{#if nodes.length === 0}
				<Alert
					variant="destructive"
					title="No target nodes available"
					description="Start backplane-agent on a host before creating a managed instance."
				>
					{#snippet icon()}
						<AlertCircleIcon />
					{/snippet}
				</Alert>
			{/if}

			<div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
				<Formsnap.Field {form} name="name">
					{#snippet children({ errors })}
						<Field.Field
							data-invalid={errors.length > 0 ? 'true' : undefined}
							class="gap-1"
						>
							<Formsnap.Control>
								{#snippet children({ props })}
									<Field.Label for={props.id} class="text-[11px] font-medium">
										Instance Name
									</Field.Label>
									<Input
										{...props}
										bind:value={$formData.name}
										placeholder="hermes-pilot-1"
										autocomplete="off"
										spellcheck={false}
										disabled={isSubmitting}
									/>
								{/snippet}
							</Formsnap.Control>
							<Formsnap.Description class="text-[11px] text-muted-foreground">
								Lowercase slug (a-z, 0-9, -, max 31 chars).
							</Formsnap.Description>
							<Formsnap.FieldErrors>
								{#snippet children({ errors: fieldErrs })}
									<Field.Error
										class="text-[11px]"
										errors={fieldErrs.map((message) => ({ message }))}
									/>
								{/snippet}
							</Formsnap.FieldErrors>
						</Field.Field>
					{/snippet}
				</Formsnap.Field>

				<Formsnap.Field {form} name="node_id">
					{#snippet children({ errors })}
						<Field.Field
							data-invalid={errors.length > 0 ? 'true' : undefined}
							class="gap-1"
						>
							<Formsnap.Control>
								{#snippet children({ props })}
									<Field.Label for={props.id} class="text-[11px] font-medium">
										Target Node
									</Field.Label>
									<Select.Root
										type="single"
										name={props.name}
										bind:value={$formData.node_id}
										onValueChange={() => {
											if ($formErrors.node_id) {
												void form.validate('node_id');
											}
										}}
									>
										<Select.Trigger
											id={props.id}
											aria-invalid={props['aria-invalid']}
											aria-describedby={props['aria-describedby']}
											disabled={nodes.length === 0 || isSubmitting}
											class="h-7 w-full rounded-none bg-background text-xs shadow-none"
										>
											<span class="truncate">{selectedNodeLabel}</span>
										</Select.Trigger>
										<Select.Content class="rounded-none shadow-none">
											{#each nodes as node (node.id)}
												<Select.Item
													value={node.id}
													label={`${node.name} (${node.status})`}
													class="rounded-none text-xs"
												>
													<span class="flex w-full items-center justify-between gap-2">
														<span class="truncate">{node.name}</span>
														<span class="font-mono text-[10px] text-muted-foreground">
															{node.status}
														</span>
													</span>
												</Select.Item>
											{/each}
										</Select.Content>
									</Select.Root>
								{/snippet}
							</Formsnap.Control>
							<Formsnap.Description class="text-[11px] text-muted-foreground">
								{#if selectedNode && selectedNode.status !== 'online'}
									Node is {selectedNode.status}; job will queue until online.
								{:else}
									Host node executing this container.
								{/if}
							</Formsnap.Description>
							<Formsnap.FieldErrors>
								{#snippet children({ errors: fieldErrs })}
									<Field.Error
										class="text-[11px]"
										errors={fieldErrs.map((message) => ({ message }))}
									/>
								{/snippet}
							</Formsnap.FieldErrors>
						</Field.Field>
					{/snippet}
				</Formsnap.Field>
			</div>

			<div class="grid grid-cols-1 gap-3 sm:grid-cols-[1fr_9rem]">
				<Formsnap.Field {form} name="image">
					{#snippet children({ errors })}
						<Field.Field
							data-invalid={errors.length > 0 ? 'true' : undefined}
							class="gap-1"
						>
							<Formsnap.Control>
								{#snippet children({ props })}
									<Field.Label for={props.id} class="text-[11px] font-medium">
										Container Image
									</Field.Label>
									<Input
										{...props}
										bind:value={$formData.image}
										placeholder="docker.io/nousresearch/hermes-agent:v1.1.2-desktop"
										autocomplete="off"
										spellcheck={false}
										class="font-mono"
										disabled={isSubmitting}
									/>
								{/snippet}
							</Formsnap.Control>
							<Formsnap.FieldErrors>
								{#snippet children({ errors: fieldErrs })}
									<Field.Error
										class="text-[11px]"
										errors={fieldErrs.map((message) => ({ message }))}
									/>
								{/snippet}
							</Formsnap.FieldErrors>
						</Field.Field>
					{/snippet}
				</Formsnap.Field>

				<Formsnap.Field {form} name="host_port">
					{#snippet children({ errors })}
						<Field.Field
							data-invalid={errors.length > 0 ? 'true' : undefined}
							class="gap-1"
						>
							<Formsnap.Control>
								{#snippet children({ props })}
									<Field.Label for={props.id} class="text-[11px] font-medium">
										Host Port
									</Field.Label>
									<Input
										{...props}
										bind:value={$formData.host_port}
										inputmode="numeric"
										placeholder="19122"
										class="font-mono tabular-nums"
										disabled={isSubmitting}
									/>
								{/snippet}
							</Formsnap.Control>
							<Formsnap.Description class="text-[11px] text-muted-foreground">
								1024–65535 (loopback).
							</Formsnap.Description>
							<Formsnap.FieldErrors>
								{#snippet children({ errors: fieldErrs })}
									<Field.Error
										class="text-[11px]"
										errors={fieldErrs.map((message) => ({ message }))}
									/>
								{/snippet}
							</Formsnap.FieldErrors>
						</Field.Field>
					{/snippet}
				</Formsnap.Field>
			</div>

			<div
				class="flex items-center justify-between gap-2 border border-border bg-muted/30 px-2.5 py-2"
			>
				<div class="flex flex-col gap-0.5">
					<Field.Label for="create-instance-advanced" class="text-[11px] font-medium">
						Resource limits, data directory &amp; environment
					</Field.Label>
					<span class="text-[11px] text-muted-foreground">
						Optional overrides; leave disabled to use agent defaults.
					</span>
				</div>
				<Switch
					id="create-instance-advanced"
					bind:checked={$formData.configure_advanced}
					disabled={isSubmitting}
				/>
			</div>

			{#if $formData.configure_advanced}
				<div class="flex flex-col gap-3 border border-border p-3">
					<div class="grid grid-cols-1 gap-3 sm:grid-cols-3">
						<Formsnap.Field {form} name="memory_mib">
							{#snippet children({ errors })}
								<Field.Field
									data-invalid={errors.length > 0 ? 'true' : undefined}
									class="gap-1"
								>
									<Formsnap.Control>
										{#snippet children({ props })}
											<Field.Label for={props.id} class="text-[11px] font-medium">
												Memory (MiB)
											</Field.Label>
											<Input
												{...props}
												bind:value={$formData.memory_mib}
												inputmode="numeric"
												placeholder="2048"
												class="font-mono tabular-nums"
												disabled={isSubmitting}
											/>
										{/snippet}
									</Formsnap.Control>
									<Formsnap.FieldErrors>
										{#snippet children({ errors: fieldErrs })}
											<Field.Error
												class="text-[11px]"
												errors={fieldErrs.map((message) => ({ message }))}
											/>
										{/snippet}
									</Formsnap.FieldErrors>
								</Field.Field>
							{/snippet}
						</Formsnap.Field>

						<Formsnap.Field {form} name="cpus">
							{#snippet children({ errors })}
								<Field.Field
									data-invalid={errors.length > 0 ? 'true' : undefined}
									class="gap-1"
								>
									<Formsnap.Control>
										{#snippet children({ props })}
											<Field.Label for={props.id} class="text-[11px] font-medium">
												CPUs (cores)
											</Field.Label>
											<Input
												{...props}
												bind:value={$formData.cpus}
												inputmode="decimal"
												placeholder="1.5"
												class="font-mono tabular-nums"
												disabled={isSubmitting}
											/>
										{/snippet}
									</Formsnap.Control>
									<Formsnap.FieldErrors>
										{#snippet children({ errors: fieldErrs })}
											<Field.Error
												class="text-[11px]"
												errors={fieldErrs.map((message) => ({ message }))}
											/>
										{/snippet}
									</Formsnap.FieldErrors>
								</Field.Field>
							{/snippet}
						</Formsnap.Field>

						<Formsnap.Field {form} name="shm_mib">
							{#snippet children({ errors })}
								<Field.Field
									data-invalid={errors.length > 0 ? 'true' : undefined}
									class="gap-1"
								>
									<Formsnap.Control>
										{#snippet children({ props })}
											<Field.Label for={props.id} class="text-[11px] font-medium">
												/dev/shm (MiB)
											</Field.Label>
											<Input
												{...props}
												bind:value={$formData.shm_mib}
												inputmode="numeric"
												placeholder="64"
												class="font-mono tabular-nums"
												disabled={isSubmitting}
											/>
										{/snippet}
									</Formsnap.Control>
									<Formsnap.FieldErrors>
										{#snippet children({ errors: fieldErrs })}
											<Field.Error
												class="text-[11px]"
												errors={fieldErrs.map((message) => ({ message }))}
											/>
										{/snippet}
									</Formsnap.FieldErrors>
								</Field.Field>
							{/snippet}
						</Formsnap.Field>
					</div>

					<Formsnap.Field {form} name="data_dir">
						{#snippet children({ errors })}
							<Field.Field
								data-invalid={errors.length > 0 ? 'true' : undefined}
								class="gap-1"
							>
								<Formsnap.Control>
									{#snippet children({ props })}
										<Field.Label for={props.id} class="text-[11px] font-medium">
											Data Directory (optional)
										</Field.Label>
										<Input
											{...props}
											bind:value={$formData.data_dir}
											placeholder="Relative to agent data root (default: instance name)"
											autocomplete="off"
											spellcheck={false}
											class="font-mono"
											disabled={isSubmitting}
										/>
									{/snippet}
								</Formsnap.Control>
								<Formsnap.Description class="text-[11px] text-muted-foreground">
									Must stay strictly within the agent data root; no ".." traversal.
								</Formsnap.Description>
								<Formsnap.FieldErrors>
									{#snippet children({ errors: fieldErrs })}
										<Field.Error
											class="text-[11px]"
											errors={fieldErrs.map((message) => ({ message }))}
										/>
									{/snippet}
								</Formsnap.FieldErrors>
							</Field.Field>
						{/snippet}
					</Formsnap.Field>

					<Formsnap.Field {form} name="env_text">
						{#snippet children({ errors })}
							<Field.Field
								data-invalid={errors.length > 0 ? 'true' : undefined}
								class="gap-1"
							>
								<Formsnap.Control>
									{#snippet children({ props })}
										<Field.Label for={props.id} class="text-[11px] font-medium">
											Environment Variables (optional)
										</Field.Label>
										<Textarea
											{...props}
											bind:value={$formData.env_text}
											rows={3}
											placeholder="HERMES_MODE=desktop&#10;TZ=UTC"
											spellcheck={false}
											class="font-mono"
											disabled={isSubmitting}
										/>
									{/snippet}
								</Formsnap.Control>
								<Formsnap.Description class="text-[11px] text-muted-foreground">
									One KEY=VALUE entry per line. Blank lines are ignored.
								</Formsnap.Description>
								<Formsnap.FieldErrors>
									{#snippet children({ errors: fieldErrs })}
										<Field.Error
											class="text-[11px]"
											errors={fieldErrs.map((message) => ({ message }))}
										/>
									{/snippet}
								</Formsnap.FieldErrors>
							</Field.Field>
						{/snippet}
					</Formsnap.Field>
				</div>
			{/if}

			{#if apiError}
				<Alert
					variant="destructive"
					title={apiError.code
						? `Create request rejected (${apiError.code})`
						: 'Create request failed'}
					description={apiError.message}
				>
					{#snippet icon()}
						<AlertCircleIcon />
					{/snippet}
					{#if apiError.details}
						<p class="mt-1 font-mono text-[11px]">{apiError.details}</p>
					{/if}
				</Alert>
			{/if}

			<Dialog.Footer class="border-t border-border pt-3">
				<Button
					type="button"
					variant="outline"
					size="sm"
					disabled={isSubmitting}
					onclick={() => (open = false)}
				>
					Cancel
				</Button>
				<Button
					type="submit"
					variant="default"
					size="sm"
					disabled={isSubmitting || nodes.length === 0}
				>
					{#if isSubmitting}
						<Spinner class="size-3" />
						<span>Creating...</span>
					{:else}
						<PlusIcon class="size-3" />
						<span>Create Instance</span>
					{/if}
				</Button>
			</Dialog.Footer>
		</form>
	</Dialog.Content>
</Dialog.Root>
