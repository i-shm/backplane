<script lang="ts">
	import { createMutation, useQueryClient } from '@tanstack/svelte-query';
	import AlertCircleIcon from '@lucide/svelte/icons/alert-circle';
	import InfoIcon from '@lucide/svelte/icons/info';
	import SlidersHorizontalIcon from '@lucide/svelte/icons/sliders-horizontal';
	import * as Formsnap from 'formsnap';
	import { toast } from 'svelte-sonner';
	import { defaults, superForm } from 'sveltekit-superforms';
	import { zod4Client } from 'sveltekit-superforms/adapters';
	import { formatApiError } from '$lib/api/client';
	import {
		getFleetQueryKey,
		patchInstanceResourcesMutation
	} from '$lib/api/generated/@tanstack/svelte-query.gen';
	import type {
		FleetSnapshot,
		InstanceResources,
		InstanceSummary,
		UpdateInstanceResourcesResponse
	} from '$lib/api/generated/types.gen';
	import Alert from '$lib/components/app/alert.svelte';
	import Button from '$lib/components/app/button.svelte';
	import Input from '$lib/components/app/input.svelte';
	import Spinner from '$lib/components/app/spinner.svelte';
	import * as Dialog from '$lib/components/ui/dialog/index.js';
	import * as Field from '$lib/components/ui/field/index.js';
	import { formatBytes, formatNumber } from '$lib/format';
	import {
		buildEditResourcesRequest,
		createDefaultEditResourcesForm,
		editResourcesSchema,
		formatEditResourcesValidationError
	} from '$lib/forms/edit-resources';
	import { t } from '$lib/i18n';

	let {
		open = $bindable(false),
		instance,
		savedResources = null,
		onUpdated
	}: {
		open?: boolean;
		instance: InstanceSummary | null;
		savedResources?: InstanceResources | null;
		onUpdated?: (response: UpdateInstanceResourcesResponse) => void;
	} = $props();

	const queryClient = useQueryClient();

	let rawApiError = $state<unknown>(null);
	const apiError = $derived(rawApiError !== null ? formatApiError(rawApiError) : null);
	let initializedForId = $state<string | null>(null);

	const resourcesMutation = createMutation(() => ({
		...patchInstanceResourcesMutation()
	}));

	const form = superForm(
		defaults(createDefaultEditResourcesForm(), zod4Client(editResourcesSchema), {
			id: 'edit-instance-resources'
		}),
		{
			SPA: true,
			validators: zod4Client(editResourcesSchema),
			validationMethod: 'auto',
			applyAction: false,
			invalidateAll: false,
			resetForm: false,
			onUpdate: async ({ form: updatedForm, cancel }) => {
				if (!updatedForm.valid || !instance || instance.managed !== true) {
					return;
				}

				cancel();
				rawApiError = null;

				const target = instance;
				const body = buildEditResourcesRequest(updatedForm.data);

				try {
					const response = await resourcesMutation.mutateAsync({
						path: { id: target.id },
						body
					});

					// Immediately apply the confirmed updated instance summary to the cached fleet
					// snapshot, then trigger a background refetch for full consistency.
					queryClient.setQueryData<FleetSnapshot>(getFleetQueryKey(), (prev) => {
						if (!prev) return prev;
						return {
							...prev,
							instances: prev.instances.map((item) =>
								item.id === response.instance.id ? response.instance : item
							)
						};
					});
					void queryClient.invalidateQueries({ queryKey: getFleetQueryKey() });

					toast.success(
						t('toast.resourcesSaved', {
							name: response.instance.name,
							revision: formatNumber(response.instance.revision ?? 0)
						}),
						{
							description: t('toast.resourcesSavedDesc')
						}
					);

					rawApiError = null;
					initializedForId = null;
					form.reset({ data: createDefaultEditResourcesForm() });
					open = false;

					onUpdated?.(response);
				} catch (error) {
					rawApiError = error;
					const formatted = formatApiError(error);
					toast.error(
						formatted.code
							? t('toast.resourcesFailedWithCode', { code: formatted.code })
							: t('toast.resourcesFailed'),
						{
							description: formatted.message
						}
					);
				}
			}
		}
	);

	const { form: formData, errors: formErrors, enhance } = form;

	const isSubmitting = $derived(resourcesMutation.isPending);
	const rootErrors = $derived($formErrors._errors ?? []);

	$effect(() => {
		if (!open || !instance) {
			initializedForId = null;
			return;
		}
		if (initializedForId !== instance.id) {
			initializedForId = instance.id;
			rawApiError = null;
			form.reset({ data: createDefaultEditResourcesForm() });
		}
	});
</script>

{#if instance}
	<Dialog.Root bind:open>
		<Dialog.Content
			class="flex max-h-[calc(100dvh-1rem)] max-w-[calc(100vw-1rem)] flex-col gap-0 overflow-hidden rounded-none border border-border border-t-2 border-t-primary bg-card p-0 ring-0 shadow-none sm:max-w-lg"
		>
			<Dialog.Header class="shrink-0 border-b border-border bg-background/80 px-4 py-3 pr-10">
				<span class="bp-kicker bp-signal-text">{t('cmd.resources')}</span>
				<Dialog.Title class="break-words text-sm font-semibold tracking-tight text-foreground">
					{t('resourcesDialog.title', { name: instance.name })}
				</Dialog.Title>
				<Dialog.Description class="break-words text-[11px] text-muted-foreground">
					{t('resourcesDialog.description', { name: instance.name })}
				</Dialog.Description>
			</Dialog.Header>

			<form
				method="POST"
				use:enhance
				novalidate
				class="flex min-h-0 flex-1 flex-col overflow-hidden"
			>
				<div class="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-4 py-3">
					<Alert
						title={t('resourcesDialog.appliesNote.title')}
						description={t('resourcesDialog.appliesNote.desc')}
					>
						{#snippet icon()}
							<InfoIcon />
						{/snippet}
						{#if instance.profile === 'desktop'}
							<p class="mt-1 text-[11px] text-muted-foreground">
								{t('resourcesDialog.desktopHint')}
							</p>
						{/if}
					</Alert>

					{#if savedResources}
						<div class="flex flex-col gap-1.5 border border-border bg-background/60 p-2.5 text-[11px]">
							<span class="bp-kicker">
								{t('resourcesDialog.savedHeading', {
									revision: formatNumber(instance.revision ?? 0)
								})}
							</span>
							<dl class="grid grid-cols-2 gap-x-3 gap-y-1 tabular-nums">
								<div class="flex justify-between gap-2">
									<dt class="text-muted-foreground">{t('runtime.resources.memory')}</dt>
									<dd class="font-mono text-foreground">
										{formatBytes(savedResources.memory_bytes)}
									</dd>
								</div>
								<div class="flex justify-between gap-2">
									<dt class="text-muted-foreground">{t('runtime.resources.cpus')}</dt>
									<dd class="font-mono text-foreground">
										{savedResources.cpus != null
											? t('runtime.resources.cpusValue', {
													count: formatNumber(savedResources.cpus, {
														maximumFractionDigits: 2
													})
												})
											: '—'}
									</dd>
								</div>
								<div class="flex justify-between gap-2">
									<dt class="text-muted-foreground">{t('runtime.resources.shm')}</dt>
									<dd class="font-mono text-foreground">
										{formatBytes(savedResources.shm_bytes)}
									</dd>
								</div>
								<div class="flex justify-between gap-2">
									<dt class="text-muted-foreground">{t('runtime.resources.pids')}</dt>
									<dd class="font-mono text-foreground">
										{savedResources.pids_limit != null
											? formatNumber(savedResources.pids_limit)
											: '—'}
									</dd>
								</div>
							</dl>
						</div>
					{/if}

					<div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
						<Formsnap.Field {form} name="memory_gib">
							{#snippet children({ errors })}
								<Field.Field data-invalid={errors.length > 0 ? 'true' : undefined} class="gap-1">
									<Formsnap.Control>
										{#snippet children({ props })}
											<Field.Label for={props.id} class="text-[11px] font-medium">
												{t('resourcesDialog.field.memoryGib.label')}
											</Field.Label>
											<Input
												{...props}
												bind:value={$formData.memory_gib}
												inputmode="decimal"
												placeholder={t('resourcesDialog.field.memoryGib.placeholder')}
												class="min-h-10 font-mono tabular-nums sm:min-h-0"
												disabled={isSubmitting}
											/>
										{/snippet}
									</Formsnap.Control>
									<Formsnap.Description class="text-[11px] text-muted-foreground">
										{t('resourcesDialog.field.memoryGib.help')}
									</Formsnap.Description>
									<Formsnap.FieldErrors>
										{#snippet children({ errors: fieldErrs })}
											<Field.Error
												class="text-[11px]"
												errors={fieldErrs.map((message) => ({
													message: formatEditResourcesValidationError(message)
												}))}
											/>
										{/snippet}
									</Formsnap.FieldErrors>
								</Field.Field>
							{/snippet}
						</Formsnap.Field>

						<Formsnap.Field {form} name="cpus">
							{#snippet children({ errors })}
								<Field.Field data-invalid={errors.length > 0 ? 'true' : undefined} class="gap-1">
									<Formsnap.Control>
										{#snippet children({ props })}
											<Field.Label for={props.id} class="text-[11px] font-medium">
												{t('resourcesDialog.field.cpus.label')}
											</Field.Label>
											<Input
												{...props}
												bind:value={$formData.cpus}
												inputmode="decimal"
												placeholder={t('resourcesDialog.field.cpus.placeholder')}
												class="min-h-10 font-mono tabular-nums sm:min-h-0"
												disabled={isSubmitting}
											/>
										{/snippet}
									</Formsnap.Control>
									<Formsnap.Description class="text-[11px] text-muted-foreground">
										{t('resourcesDialog.field.cpus.help')}
									</Formsnap.Description>
									<Formsnap.FieldErrors>
										{#snippet children({ errors: fieldErrs })}
											<Field.Error
												class="text-[11px]"
												errors={fieldErrs.map((message) => ({
													message: formatEditResourcesValidationError(message)
												}))}
											/>
										{/snippet}
									</Formsnap.FieldErrors>
								</Field.Field>
							{/snippet}
						</Formsnap.Field>

						<Formsnap.Field {form} name="shm_gib">
							{#snippet children({ errors })}
								<Field.Field data-invalid={errors.length > 0 ? 'true' : undefined} class="gap-1">
									<Formsnap.Control>
										{#snippet children({ props })}
											<Field.Label for={props.id} class="text-[11px] font-medium">
												{t('resourcesDialog.field.shmGib.label')}
											</Field.Label>
											<Input
												{...props}
												bind:value={$formData.shm_gib}
												inputmode="decimal"
												placeholder={t('resourcesDialog.field.shmGib.placeholder')}
												class="min-h-10 font-mono tabular-nums sm:min-h-0"
												disabled={isSubmitting}
											/>
										{/snippet}
									</Formsnap.Control>
									<Formsnap.Description class="text-[11px] text-muted-foreground">
										{t('resourcesDialog.field.shmGib.help')}
									</Formsnap.Description>
									<Formsnap.FieldErrors>
										{#snippet children({ errors: fieldErrs })}
											<Field.Error
												class="text-[11px]"
												errors={fieldErrs.map((message) => ({
													message: formatEditResourcesValidationError(message)
												}))}
											/>
										{/snippet}
									</Formsnap.FieldErrors>
								</Field.Field>
							{/snippet}
						</Formsnap.Field>

						<Formsnap.Field {form} name="pids_limit">
							{#snippet children({ errors })}
								<Field.Field data-invalid={errors.length > 0 ? 'true' : undefined} class="gap-1">
									<Formsnap.Control>
										{#snippet children({ props })}
											<Field.Label for={props.id} class="text-[11px] font-medium">
												{t('resourcesDialog.field.pidsLimit.label')}
											</Field.Label>
											<Input
												{...props}
												bind:value={$formData.pids_limit}
												inputmode="numeric"
												placeholder={t('resourcesDialog.field.pidsLimit.placeholder')}
												class="min-h-10 font-mono tabular-nums sm:min-h-0"
												disabled={isSubmitting}
											/>
										{/snippet}
									</Formsnap.Control>
									<Formsnap.Description class="text-[11px] text-muted-foreground">
										{t('resourcesDialog.field.pidsLimit.help')}
									</Formsnap.Description>
									<Formsnap.FieldErrors>
										{#snippet children({ errors: fieldErrs })}
											<Field.Error
												class="text-[11px]"
												errors={fieldErrs.map((message) => ({
													message: formatEditResourcesValidationError(message)
												}))}
											/>
										{/snippet}
									</Formsnap.FieldErrors>
								</Field.Field>
							{/snippet}
						</Formsnap.Field>
					</div>

					{#if rootErrors.length > 0}
						<Field.Error
							class="text-[11px]"
							errors={rootErrors.map((message) => ({
								message: formatEditResourcesValidationError(message)
							}))}
						/>
					{/if}

					{#if apiError}
						<Alert
							variant="destructive"
							title={apiError.code
								? t('resourcesDialog.errorTitleWithCode', { code: apiError.code })
								: t('resourcesDialog.errorTitle')}
							description={apiError.message}
						>
							{#snippet icon()}
								<AlertCircleIcon />
							{/snippet}
							{#if apiError.details}
								<p class="mt-1 break-all font-mono text-[11px]">{apiError.details}</p>
							{/if}
						</Alert>
					{/if}
				</div>

				<Dialog.Footer class="shrink-0 border-t border-border bg-background/80 px-4 py-3">
					<Button
						type="button"
						variant="outline"
						size="sm"
						class="min-h-11 w-full font-mono text-[11px] uppercase tracking-[0.04em] sm:min-h-0 sm:w-auto"
						disabled={isSubmitting}
						onclick={() => (open = false)}
					>
						{t('common.cancel')}
					</Button>
					<Button
						type="submit"
						variant="default"
						size="sm"
						class="min-h-11 w-full font-mono text-[11px] uppercase tracking-[0.04em] sm:min-h-0 sm:w-auto"
						disabled={isSubmitting || instance.managed !== true}
					>
						{#if isSubmitting}
							<Spinner class="size-3" />
							<span>{t('resourcesDialog.submitting')}</span>
						{:else}
							<SlidersHorizontalIcon class="size-3" />
							<span>{t('resourcesDialog.submit')}</span>
						{/if}
					</Button>
				</Dialog.Footer>
			</form>
		</Dialog.Content>
	</Dialog.Root>
{/if}
