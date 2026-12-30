<script lang="ts">
	import { createMutation, useQueryClient } from '@tanstack/svelte-query';
	import AlertCircleIcon from '@lucide/svelte/icons/alert-circle';
	import ArchiveIcon from '@lucide/svelte/icons/archive';
	import DownloadIcon from '@lucide/svelte/icons/download';
	import ShieldAlertIcon from '@lucide/svelte/icons/shield-alert';
	import TrashIcon from '@lucide/svelte/icons/trash';
	import TriangleAlertIcon from '@lucide/svelte/icons/triangle-alert';
	import * as Formsnap from 'formsnap';
	import { toast } from 'svelte-sonner';
	import { defaults, superForm } from 'sveltekit-superforms';
	import { zod4Client } from 'sveltekit-superforms/adapters';
	import { createIdempotencyKey, formatApiError } from '$lib/api/client';
	import {
		getFleetQueryKey,
		postInstanceRemoveMutation
	} from '$lib/api/generated/@tanstack/svelte-query.gen';
	import type {
		InstanceSummary,
		JobSummary,
		RemoveInstanceRequest
	} from '$lib/api/generated/types.gen';
	import Alert from '$lib/components/app/alert.svelte';
	import Button from '$lib/components/app/button.svelte';
	import Input from '$lib/components/app/input.svelte';
	import Spinner from '$lib/components/app/spinner.svelte';
	import { Checkbox } from '$lib/components/ui/checkbox/index.js';
	import * as Dialog from '$lib/components/ui/dialog/index.js';
	import * as Field from '$lib/components/ui/field/index.js';
	import * as RadioGroup from '$lib/components/ui/radio-group/index.js';
	import { formatJobStatus, formatRemoveMode } from '$lib/format';
	import {
		buildRemoveInstanceRequest,
		createDefaultRemoveForm,
		formatRemoveValidationError,
		removeInstanceSchema,
		type RemoveChoice
	} from '$lib/forms/remove-instance';
	import { t } from '$lib/i18n';

	let {
		open = $bindable(false),
		instance,
		onSubmitted
	}: {
		open?: boolean;
		instance: InstanceSummary | null;
		onSubmitted?: (
			job: JobSummary,
			instance: InstanceSummary,
			request: RemoveInstanceRequest
		) => void;
	} = $props();

	const queryClient = useQueryClient();

	let rawApiError = $state<unknown>(null);
	const apiError = $derived(rawApiError !== null ? formatApiError(rawApiError) : null);
	let lastSubmittedFingerprint = $state<string | null>(null);
	let currentIdempotencyKey = $state<string>(createIdempotencyKey('web-remove'));
	let initializedForId = $state<string | null>(null);

	const removeMutation = createMutation(() => ({
		...postInstanceRemoveMutation()
	}));

	const form = superForm(
		defaults(createDefaultRemoveForm(''), zod4Client(removeInstanceSchema), {
			id: 'remove-instance'
		}),
		{
			SPA: true,
			validators: zod4Client(removeInstanceSchema),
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
				const body = buildRemoveInstanceRequest(updatedForm.data);
				const fingerprint = `${target.id}:${JSON.stringify(body)}`;
				if (fingerprint !== lastSubmittedFingerprint) {
					currentIdempotencyKey = createIdempotencyKey('web-remove');
					lastSubmittedFingerprint = fingerprint;
				}

				try {
					const response = await removeMutation.mutateAsync({
						path: { id: target.id },
						body,
						headers: {
							'Idempotency-Key': currentIdempotencyKey
						}
					});

					toast.success(
						t('toast.removeQueued', {
							mode: formatRemoveMode(body.mode),
							name: target.name
						}),
						{
							description: t('toast.jobDetail', {
								id: response.job.id,
								status: formatJobStatus(response.job.status)
							})
						}
					);

					lastSubmittedFingerprint = null;
					currentIdempotencyKey = createIdempotencyKey('web-remove');
					rawApiError = null;
					initializedForId = null;
					form.reset({ data: createDefaultRemoveForm(target.name) });
					open = false;

					void queryClient.invalidateQueries({ queryKey: getFleetQueryKey() });
					onSubmitted?.(response.job, target, body);
				} catch (error) {
					rawApiError = error;
					const formatted = formatApiError(error);
					toast.error(
						formatted.code
							? t('toast.removeFailedWithCode', {
									mode: formatRemoveMode(body.mode),
									code: formatted.code
								})
							: t('toast.removeFailed', { mode: formatRemoveMode(body.mode) }),
						{
							description: formatted.message
						}
					);
				}
			}
		}
	);

	const { form: formData, enhance } = form;

	const isSubmitting = $derived(removeMutation.isPending);

	$effect(() => {
		if (!open || !instance) {
			initializedForId = null;
			return;
		}
		if (initializedForId !== instance.id) {
			initializedForId = instance.id;
			rawApiError = null;
			lastSubmittedFingerprint = null;
			currentIdempotencyKey = createIdempotencyKey('web-remove');
			form.reset({ data: createDefaultRemoveForm(instance.name) });
		}
	});

	const modeOptions = $derived<
		ReadonlyArray<{
			value: RemoveChoice;
			id: string;
			title: string;
			description: string;
			destructive: boolean;
		}>
	>([
		{
			value: 'delete_keep',
			id: 'remove-mode-delete-keep',
			title: t('removeDialog.mode.deleteKeep.title'),
			description: t('removeDialog.mode.deleteKeep.desc'),
			destructive: false
		},
		{
			value: 'delete_all',
			id: 'remove-mode-delete-all',
			title: t('removeDialog.mode.deleteAll.title'),
			description: t('removeDialog.mode.deleteAll.desc'),
			destructive: true
		},
		{
			value: 'archive',
			id: 'remove-mode-archive',
			title: t('removeDialog.mode.archive.title'),
			description: t('removeDialog.mode.archive.desc'),
			destructive: false
		},
		{
			value: 'export',
			id: 'remove-mode-export',
			title: t('removeDialog.mode.export.title'),
			description: t('removeDialog.mode.export.desc'),
			destructive: false
		}
	]);

	const requiresNameConfirmation = $derived($formData.choice === 'delete_all');
	const isZipMode = $derived($formData.choice === 'archive' || $formData.choice === 'export');
	const confirmNameMatches = $derived(
		instance !== null && $formData.confirm_name.trim() === instance.name
	);
	const canSubmit = $derived(
		!isSubmitting &&
			instance !== null &&
			instance.managed === true &&
			(!requiresNameConfirmation || confirmNameMatches)
	);

	const submitLabel = $derived.by(() => {
		switch ($formData.choice) {
			case 'delete_keep':
				return t('removeDialog.submit.deleteKeep');
			case 'delete_all':
				return t('removeDialog.submit.deleteAll');
			case 'archive':
				return t('removeDialog.submit.archive');
			case 'export':
				return t('removeDialog.submit.export');
		}
	});

	const isDestructiveSubmit = $derived($formData.choice !== 'export');
</script>

{#if instance}
	<Dialog.Root bind:open>
		<Dialog.Content
			class="flex max-h-[calc(100dvh-1rem)] max-w-[calc(100vw-1rem)] flex-col gap-0 overflow-hidden rounded-none border border-border border-t-2 bg-card p-0 ring-0 shadow-none sm:max-w-lg {isDestructiveSubmit
				? 'border-t-destructive'
				: 'border-t-primary'}"
		>
			<Dialog.Header class="shrink-0 border-b border-border bg-background/80 px-4 py-3 pr-10">
				<span class="bp-kicker {isDestructiveSubmit ? 'bp-danger-text' : 'bp-signal-text'}">
					{t('cmd.remove')}
				</span>
				<Dialog.Title class="break-words text-sm font-semibold tracking-tight text-foreground">
					{t('removeDialog.title', { name: instance.name })}
				</Dialog.Title>
				<Dialog.Description class="break-words text-[11px] text-muted-foreground">
					{t('removeDialog.description', { name: instance.name, nodeId: instance.node_id })}
				</Dialog.Description>
			</Dialog.Header>

			<form
				method="POST"
				use:enhance
				novalidate
				class="flex min-h-0 flex-1 flex-col overflow-hidden"
			>
				<div class="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-4 py-3">
					<Formsnap.Field {form} name="choice">
						{#snippet children()}
							<Field.Set class="gap-1.5">
								<Field.Legend variant="label" class="mb-0 text-[11px] font-medium">
									{t('removeDialog.modeLabel')}
								</Field.Legend>
								<Formsnap.Control>
									{#snippet children({ props })}
										<RadioGroup.Root
											id={props.id}
											name={props.name}
											aria-describedby={props['aria-describedby']}
											value={$formData.choice}
											onValueChange={(next) => {
												if (
													next === 'delete_keep' ||
													next === 'delete_all' ||
													next === 'archive' ||
													next === 'export'
												) {
													$formData.choice = next;
												}
											}}
											disabled={isSubmitting}
											aria-label={t('removeDialog.modeLabel')}
											class="grid gap-2"
										>
											{#each modeOptions as opt (opt.value)}
												{@const selected = $formData.choice === opt.value}
												<label
													for={opt.id}
													class="bp-transition flex min-h-11 cursor-pointer items-start gap-2.5 border p-2.5 {selected
														? opt.destructive
															? 'border-destructive bg-destructive/10'
															: 'border-primary bg-[var(--bp-signal-dim)]'
														: 'border-border bg-background/60 hover:bg-accent/40'} {isSubmitting
														? 'pointer-events-none opacity-60'
														: ''}"
												>
													<RadioGroup.Item id={opt.id} value={opt.value} class="mt-0.5" />
													<div class="flex min-w-0 flex-1 flex-col gap-0.5">
														<span
															class="break-words text-xs font-medium {opt.destructive
																? 'text-destructive'
																: 'text-foreground'}"
														>
															{opt.title}
														</span>
														<span class="break-words text-[11px] text-muted-foreground">
															{opt.description}
														</span>
													</div>
												</label>
											{/each}
										</RadioGroup.Root>
									{/snippet}
								</Formsnap.Control>
							</Field.Set>
						{/snippet}
					</Formsnap.Field>

					{#if isZipMode}
						<Alert
							title={t('removeDialog.securityNotice.title')}
							description={t('removeDialog.securityNotice.desc')}
						>
							{#snippet icon()}
								<ShieldAlertIcon />
							{/snippet}
						</Alert>
					{/if}

					{#if $formData.choice === 'archive'}
						<div class="flex flex-col gap-2 border border-border bg-background/60 p-2.5">
							<label
								for="remove-archive-delete-data"
								class="flex min-h-9 cursor-pointer items-start gap-2.5 text-xs text-foreground"
							>
								<Checkbox
									id="remove-archive-delete-data"
									bind:checked={$formData.archive_delete_data}
									disabled={isSubmitting}
									class="mt-0.5 rounded-none"
								/>
								<span class="min-w-0 flex-1 break-words leading-snug">
									{t('removeDialog.archiveDeleteData.label')}
								</span>
							</label>

							{#if $formData.archive_delete_data}
								<Alert
									variant="destructive"
									title={t('removeDialog.archiveDeleteData.warningTitle')}
									description={t('removeDialog.archiveDeleteData.warningDesc')}
								>
									{#snippet icon()}
										<TriangleAlertIcon />
									{/snippet}
								</Alert>
							{/if}
						</div>
					{/if}

					{#if requiresNameConfirmation}
						<div class="flex flex-col gap-2.5">
							<Alert
								variant="destructive"
								title={t('removeDialog.deleteAllWarning.title')}
								description={t('removeDialog.deleteAllWarning.desc', {
									name: instance.name
								})}
							>
								{#snippet icon()}
									<TriangleAlertIcon />
								{/snippet}
							</Alert>

							<Formsnap.Field {form} name="confirm_name">
								{#snippet children({ errors })}
									<Field.Field
										data-invalid={errors.length > 0 ? 'true' : undefined}
										class="gap-1"
									>
										<Formsnap.Control>
											{#snippet children({ props })}
												<Field.Label for={props.id} class="break-words text-[11px] font-medium">
													{t('removeDialog.confirmName.label', { name: instance.name })}
												</Field.Label>
												<Input
													{...props}
													bind:value={$formData.confirm_name}
													placeholder={t('removeDialog.confirmName.placeholder', {
														name: instance.name
													})}
													autocomplete="off"
													spellcheck={false}
													disabled={isSubmitting}
													class="min-h-10 font-mono sm:min-h-0"
												/>
											{/snippet}
										</Formsnap.Control>
										<Formsnap.FieldErrors>
											{#snippet children({ errors: fieldErrs })}
												<Field.Error
													class="text-[11px]"
													errors={fieldErrs.map((message) => ({
														message: formatRemoveValidationError(
															message,
															instance?.name ?? ''
														)
													}))}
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
								? t('removeDialog.errorTitleWithCode', { code: apiError.code })
								: t('removeDialog.errorTitle')}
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
						variant={isDestructiveSubmit ? 'destructive' : 'default'}
						size="sm"
						class="min-h-11 w-full font-mono text-[11px] uppercase tracking-[0.04em] sm:min-h-0 sm:w-auto"
						disabled={!canSubmit}
					>
						{#if isSubmitting}
							<Spinner class="size-3" />
							<span>{t('removeDialog.submitting')}</span>
						{:else if $formData.choice === 'export'}
							<DownloadIcon class="size-3" />
							<span>{submitLabel}</span>
						{:else if $formData.choice === 'archive'}
							<ArchiveIcon class="size-3" />
							<span>{submitLabel}</span>
						{:else}
							<TrashIcon class="size-3" />
							<span>{submitLabel}</span>
						{/if}
					</Button>
				</Dialog.Footer>
			</form>
		</Dialog.Content>
	</Dialog.Root>
{/if}
