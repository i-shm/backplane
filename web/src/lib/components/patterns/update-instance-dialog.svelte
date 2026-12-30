<script lang="ts">
	import { createMutation, useQueryClient } from '@tanstack/svelte-query';
	import AlertCircleIcon from '@lucide/svelte/icons/alert-circle';
	import CircleArrowUpIcon from '@lucide/svelte/icons/circle-arrow-up';
	import TriangleAlertIcon from '@lucide/svelte/icons/triangle-alert';
	import * as Formsnap from 'formsnap';
	import { toast } from 'svelte-sonner';
	import { defaults, superForm } from 'sveltekit-superforms';
	import { zod4Client } from 'sveltekit-superforms/adapters';
	import { createIdempotencyKey, formatApiError } from '$lib/api/client';
	import {
		getFleetQueryKey,
		postInstanceUpdateMutation
	} from '$lib/api/generated/@tanstack/svelte-query.gen';
	import type { InstanceSummary, JobSummary } from '$lib/api/generated/types.gen';
	import Alert from '$lib/components/app/alert.svelte';
	import Button from '$lib/components/app/button.svelte';
	import CopyDigest from '$lib/components/app/copy-digest.svelte';
	import Input from '$lib/components/app/input.svelte';
	import Spinner from '$lib/components/app/spinner.svelte';
	import StatusBadge from '$lib/components/app/status-badge.svelte';
	import * as Dialog from '$lib/components/ui/dialog/index.js';
	import * as Field from '$lib/components/ui/field/index.js';
	import { formatJobStatus } from '$lib/format';
	import {
		buildUpdateInstanceRequest,
		createDefaultUpdateForm,
		formatUpdateValidationError,
		updateInstanceSchema
	} from '$lib/forms/update-instance';
	import { t } from '$lib/i18n';

	let {
		open = $bindable(false),
		instance,
		onSubmitted
	}: {
		open?: boolean;
		instance: InstanceSummary | null;
		onSubmitted?: (job: JobSummary, instance: InstanceSummary) => void;
	} = $props();

	const queryClient = useQueryClient();

	let rawApiError = $state<unknown>(null);
	const apiError = $derived(rawApiError !== null ? formatApiError(rawApiError) : null);
	let lastSubmittedFingerprint = $state<string | null>(null);
	let currentIdempotencyKey = $state<string>(createIdempotencyKey('web-update'));
	let initializedForKey = $state<string | null>(null);

	const updateMutation = createMutation(() => ({
		...postInstanceUpdateMutation()
	}));

	const form = superForm(
		defaults(createDefaultUpdateForm(''), zod4Client(updateInstanceSchema), {
			id: 'update-instance'
		}),
		{
			SPA: true,
			validators: zod4Client(updateInstanceSchema),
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
				const body = buildUpdateInstanceRequest(updatedForm.data);
				const fingerprint = `${target.id}:${body.image}`;
				if (fingerprint !== lastSubmittedFingerprint) {
					currentIdempotencyKey = createIdempotencyKey('web-update');
					lastSubmittedFingerprint = fingerprint;
				}

				try {
					const response = await updateMutation.mutateAsync({
						path: { id: target.id },
						body,
						headers: {
							'Idempotency-Key': currentIdempotencyKey
						}
					});

					toast.success(t('toast.updateQueued', { name: target.name }), {
						description: t('toast.jobDetail', {
							id: response.job.id,
							status: formatJobStatus(response.job.status)
						})
					});

					lastSubmittedFingerprint = null;
					currentIdempotencyKey = createIdempotencyKey('web-update');
					rawApiError = null;
					initializedForKey = null;
					form.reset({ data: createDefaultUpdateForm(body.image) });
					open = false;

					void queryClient.invalidateQueries({ queryKey: getFleetQueryKey() });
					onSubmitted?.(response.job, target);
				} catch (error) {
					rawApiError = error;
					const formatted = formatApiError(error);
					toast.error(
						formatted.code
							? t('toast.updateFailedWithCode', { code: formatted.code })
							: t('toast.updateFailed'),
						{
							description: formatted.message
						}
					);
				}
			}
		}
	);

	const { form: formData, enhance } = form;

	const isSubmitting = $derived(updateMutation.isPending);

	$effect(() => {
		if (!open || !instance) {
			initializedForKey = null;
			return;
		}
		const key = `${instance.id}:${instance.image}`;
		if (initializedForKey !== key) {
			initializedForKey = key;
			rawApiError = null;
			lastSubmittedFingerprint = null;
			currentIdempotencyKey = createIdempotencyKey('web-update');
			form.reset({ data: createDefaultUpdateForm(instance.image) });
		}
	});
</script>

{#if instance}
	<Dialog.Root bind:open>
		<Dialog.Content
			class="flex max-h-[calc(100dvh-1rem)] max-w-[calc(100vw-1rem)] flex-col gap-0 overflow-hidden rounded-none border border-border border-t-2 border-t-primary bg-card p-0 ring-0 shadow-none sm:max-w-lg"
		>
			<Dialog.Header class="shrink-0 border-b border-border bg-background/80 px-4 py-3 pr-10">
				<span class="bp-kicker bp-signal-text">{t('cmd.update')}</span>
				<Dialog.Title class="break-words text-sm font-semibold tracking-tight text-foreground">
					{t('updateDialog.title', { name: instance.name })}
				</Dialog.Title>
				<Dialog.Description class="break-words text-[11px] text-muted-foreground">
					{t('updateDialog.description', { name: instance.name, nodeId: instance.node_id })}
				</Dialog.Description>
			</Dialog.Header>

			<form
				method="POST"
				use:enhance
				novalidate
				class="flex min-h-0 flex-1 flex-col overflow-hidden"
			>
				<div class="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-4 py-3">
					<div class="flex flex-col gap-2 border border-border bg-background/60 p-2.5 text-xs">
						<div class="flex flex-wrap items-center justify-between gap-2">
							<span class="bp-kicker">
								{t('updateDialog.currentHeading')}
							</span>
							<StatusBadge kind="profile" value={instance.profile} />
						</div>
						<dl class="grid grid-cols-1 gap-1.5 text-[11px] sm:grid-cols-2">
							<div class="flex min-w-0 flex-col gap-0.5">
								<dt class="text-muted-foreground">{t('updateDialog.currentVersion')}</dt>
								<dd class="font-mono text-foreground">
									{instance.version?.trim() || t('runtime.versionUnknown')}
								</dd>
							</div>
							<div class="flex min-w-0 flex-col gap-0.5">
								<dt class="text-muted-foreground">{t('updateDialog.currentDigest')}</dt>
								<dd class="min-w-0">
									<CopyDigest digest={instance.image_digest} />
								</dd>
							</div>
							<div class="flex min-w-0 flex-col gap-0.5 sm:col-span-2">
								<dt class="text-muted-foreground">{t('updateDialog.currentImage')}</dt>
								<dd class="break-all font-mono text-foreground">{instance.image}</dd>
							</div>
						</dl>
					</div>

					<Formsnap.Field {form} name="image">
						{#snippet children({ errors })}
							<Field.Field data-invalid={errors.length > 0 ? 'true' : undefined} class="gap-1">
								<Formsnap.Control>
									{#snippet children({ props })}
										<Field.Label for={props.id} class="text-[11px] font-medium">
											{t('updateDialog.field.image.label')}
										</Field.Label>
										<Input
											{...props}
											bind:value={$formData.image}
											placeholder={t('updateDialog.field.image.placeholder')}
											autocomplete="off"
											spellcheck={false}
											class="min-h-10 font-mono sm:min-h-0"
											disabled={isSubmitting}
										/>
									{/snippet}
								</Formsnap.Control>
								<Formsnap.Description class="text-[11px] text-muted-foreground">
									{t('updateDialog.field.image.help')}
								</Formsnap.Description>
								<Formsnap.FieldErrors>
									{#snippet children({ errors: fieldErrs })}
										<Field.Error
											class="text-[11px]"
											errors={fieldErrs.map((message) => ({
												message: formatUpdateValidationError(message)
											}))}
										/>
									{/snippet}
								</Formsnap.FieldErrors>
							</Field.Field>
						{/snippet}
					</Formsnap.Field>

					<Alert
						title={t('updateDialog.warning.title')}
						description={t('updateDialog.warning.desc')}
					>
						{#snippet icon()}
							<TriangleAlertIcon />
						{/snippet}
					</Alert>

					{#if apiError}
						<Alert
							variant="destructive"
							title={apiError.code
								? t('updateDialog.errorTitleWithCode', { code: apiError.code })
								: t('updateDialog.errorTitle')}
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
							<span>{t('updateDialog.submitting')}</span>
						{:else}
							<CircleArrowUpIcon class="size-3" />
							<span>{t('updateDialog.submit')}</span>
						{/if}
					</Button>
				</Dialog.Footer>
			</form>
		</Dialog.Content>
	</Dialog.Root>
{/if}
