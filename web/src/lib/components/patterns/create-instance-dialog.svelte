<script lang="ts">
	import { createMutation, useQueryClient } from '@tanstack/svelte-query';
	import AlertCircleIcon from '@lucide/svelte/icons/alert-circle';
	import InfoIcon from '@lucide/svelte/icons/info';
	import MonitorIcon from '@lucide/svelte/icons/monitor';
	import PlusIcon from '@lucide/svelte/icons/plus';
	import TerminalIcon from '@lucide/svelte/icons/terminal';
	import * as Formsnap from 'formsnap';
	import { toast } from 'svelte-sonner';
	import { defaults, superForm } from 'sveltekit-superforms';
	import { zod4Client } from 'sveltekit-superforms/adapters';
	import { createIdempotencyKey, formatApiError } from '$lib/api/client';
	import {
		getFleetQueryKey,
		postInstanceMutation
	} from '$lib/api/generated/@tanstack/svelte-query.gen';
	import type {
		CreateInstanceResponse,
		InstanceProfile,
		NodeSummary
	} from '$lib/api/generated/types.gen';
	import Alert from '$lib/components/app/alert.svelte';
	import Button from '$lib/components/app/button.svelte';
	import Input from '$lib/components/app/input.svelte';
	import Spinner from '$lib/components/app/spinner.svelte';
	import Textarea from '$lib/components/app/textarea.svelte';
	import * as Dialog from '$lib/components/ui/dialog/index.js';
	import * as Field from '$lib/components/ui/field/index.js';
	import * as RadioGroup from '$lib/components/ui/radio-group/index.js';
	import * as Select from '$lib/components/ui/select/index.js';
	import { Switch } from '$lib/components/ui/switch/index.js';
	import { formatJobStatus, formatNodeStatus } from '$lib/format';
	import {
		buildCreateInstanceRequest,
		createDefaultInstanceForm,
		createInstanceSchema,
		formatValidationError
	} from '$lib/forms/create-instance';
	import { t } from '$lib/i18n';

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

	let rawApiError = $state<unknown>(null);
	const apiError = $derived(rawApiError !== null ? formatApiError(rawApiError) : null);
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
				rawApiError = null;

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

					toast.success(t('toast.createQueued', { name: response.instance.name }), {
						description: t('toast.jobDetail', {
							id: response.job.id,
							status: formatJobStatus(response.job.status)
						})
					});

					// Reset form state and rotate idempotency key for the next creation.
					lastSubmittedFingerprint = null;
					currentIdempotencyKey = createIdempotencyKey('web-create');
					rawApiError = null;
					form.reset({ data: createDefaultInstanceForm(pickDefaultNodeId()) });
					open = false;

					void queryClient.invalidateQueries({ queryKey: getFleetQueryKey() });
					onCreated?.(response);
				} catch (error) {
					rawApiError = error;
					const formatted = formatApiError(error);
					toast.error(
						formatted.code
							? t('toast.createFailedWithCode', { code: formatted.code })
							: t('toast.createFailed'),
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

	const selectedNode = $derived(nodes.find((n) => n.id === $formData.node_id) ?? null);

	const profileOptions = $derived<
		ReadonlyArray<{
			value: InstanceProfile;
			id: string;
			title: string;
			description: string;
		}>
	>([
		{
			value: 'headless',
			id: 'create-profile-headless',
			title: t('createDialog.field.profile.headless.title'),
			description: t('createDialog.field.profile.headless.desc')
		},
		{
			value: 'desktop',
			id: 'create-profile-desktop',
			title: t('createDialog.field.profile.desktop.title'),
			description: t('createDialog.field.profile.desktop.desc')
		}
	]);

	const selectedNodeLabel = $derived(
		selectedNode
			? t('createDialog.field.node.option', {
					name: selectedNode.name,
					status: formatNodeStatus(selectedNode.status)
				})
			: nodes.length === 0
				? t('createDialog.field.node.none')
				: t('createDialog.field.node.placeholder')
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
		class="flex max-h-[calc(100dvh-1rem)] max-w-[calc(100vw-1rem)] flex-col gap-0 overflow-hidden rounded-none border border-border border-t-2 border-t-primary bg-card p-0 ring-0 shadow-none sm:max-w-lg"
	>
		<Dialog.Header class="shrink-0 border-b border-border bg-background/80 px-4 py-3 pr-10">
			<span class="bp-kicker bp-signal-text">{t('cmd.create')}</span>
			<Dialog.Title class="text-sm font-semibold tracking-tight text-foreground">
				{t('createDialog.title')}
			</Dialog.Title>
			<Dialog.Description class="break-words text-[11px] text-muted-foreground">
				{t('createDialog.description')}
			</Dialog.Description>
		</Dialog.Header>

		<form
			method="POST"
			use:enhance
			novalidate
			class="flex min-h-0 flex-1 flex-col overflow-hidden"
		>
			<div class="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-4 py-3">
			{#if nodes.length === 0}
				<Alert
					variant="destructive"
					title={t('createDialog.noNodesTitle')}
					description={t('createDialog.noNodesDesc')}
				>
					{#snippet icon()}
						<AlertCircleIcon />
					{/snippet}
				</Alert>
			{/if}

			<div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
				<Formsnap.Field {form} name="name">
					{#snippet children({ errors })}
						<Field.Field data-invalid={errors.length > 0 ? 'true' : undefined} class="gap-1">
							<Formsnap.Control>
								{#snippet children({ props })}
									<Field.Label for={props.id} class="text-[11px] font-medium">
										{t('createDialog.field.name.label')}
									</Field.Label>
									<Input
										{...props}
										bind:value={$formData.name}
										placeholder={t('createDialog.field.name.placeholder')}
										autocomplete="off"
										spellcheck={false}
										class="min-h-10 sm:min-h-0"
										disabled={isSubmitting}
									/>
								{/snippet}
							</Formsnap.Control>
							<Formsnap.Description class="text-[11px] text-muted-foreground">
								{t('createDialog.field.name.help')}
							</Formsnap.Description>
							<Formsnap.FieldErrors>
								{#snippet children({ errors: fieldErrs })}
									<Field.Error
										class="text-[11px]"
										errors={fieldErrs.map((message) => ({
											message: formatValidationError(message)
										}))}
									/>
								{/snippet}
							</Formsnap.FieldErrors>
						</Field.Field>
					{/snippet}
				</Formsnap.Field>

				<Formsnap.Field {form} name="node_id">
					{#snippet children({ errors })}
						<Field.Field data-invalid={errors.length > 0 ? 'true' : undefined} class="gap-1">
							<Formsnap.Control>
								{#snippet children({ props })}
									<Field.Label for={props.id} class="text-[11px] font-medium">
										{t('createDialog.field.node.label')}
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
											class="h-9 w-full rounded-none bg-background text-xs shadow-none sm:h-7"
										>
											<span class="truncate">{selectedNodeLabel}</span>
										</Select.Trigger>
										<Select.Content class="max-w-[calc(100vw-1rem)] rounded-none shadow-none">
											{#each nodes as node (node.id)}
												{@const nodeStatusText = formatNodeStatus(node.status)}
												<Select.Item
													value={node.id}
													label={t('createDialog.field.node.option', {
														name: node.name,
														status: nodeStatusText
													})}
													class="min-h-10 rounded-none text-xs sm:min-h-0"
												>
													<span class="flex w-full items-center justify-between gap-2">
														<span class="truncate">{node.name}</span>
														<span class="text-[10px] text-muted-foreground">
															{nodeStatusText}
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
									{t('createDialog.field.node.helpNotOnline', {
										status: formatNodeStatus(selectedNode.status)
									})}
								{:else}
									{t('createDialog.field.node.helpOnline')}
								{/if}
							</Formsnap.Description>
							<Formsnap.FieldErrors>
								{#snippet children({ errors: fieldErrs })}
									<Field.Error
										class="text-[11px]"
										errors={fieldErrs.map((message) => ({
											message: formatValidationError(message)
										}))}
									/>
								{/snippet}
							</Formsnap.FieldErrors>
						</Field.Field>
					{/snippet}
				</Formsnap.Field>
			</div>

			<Formsnap.Field {form} name="profile">
				{#snippet children()}
					<Field.Set class="gap-1.5">
						<Field.Legend variant="label" class="mb-0 text-[11px] font-medium">
							{t('createDialog.field.profile.label')}
						</Field.Legend>
						<Formsnap.Control>
							{#snippet children({ props })}
								<RadioGroup.Root
									id={props.id}
									name={props.name}
									aria-describedby={props['aria-describedby']}
									aria-label={t('createDialog.field.profile.label')}
									value={$formData.profile}
									onValueChange={(next) => {
										if (next === 'headless' || next === 'desktop') {
											$formData.profile = next;
										}
									}}
									disabled={isSubmitting}
									class="grid grid-cols-1 gap-2 sm:grid-cols-2"
								>
									{#each profileOptions as opt (opt.value)}
										{@const selected = $formData.profile === opt.value}
										<label
											for={opt.id}
											class="bp-transition flex min-h-11 cursor-pointer items-start gap-2.5 border p-2.5 {selected
												? 'border-primary bg-[var(--bp-signal-dim)]'
												: 'border-border bg-background/60 hover:bg-accent/40'} {isSubmitting
												? 'pointer-events-none opacity-60'
												: ''}"
										>
											<RadioGroup.Item id={opt.id} value={opt.value} class="mt-0.5" />
											<div class="flex min-w-0 flex-1 flex-col gap-0.5">
												<span
													class="inline-flex items-center gap-1.5 text-xs font-medium text-foreground"
												>
													{#if opt.value === 'desktop'}
														<MonitorIcon class="size-3 shrink-0" />
													{:else}
														<TerminalIcon class="size-3 shrink-0" />
													{/if}
													<span class="truncate">{opt.title}</span>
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

			{#if $formData.profile === 'desktop'}
				<Alert
					title={t('createDialog.desktopHint.title')}
					description={t('createDialog.desktopHint.desc')}
				>
					{#snippet icon()}
						<InfoIcon />
					{/snippet}
				</Alert>
			{/if}

			<div class="grid grid-cols-1 gap-3 sm:grid-cols-[1fr_9rem]">
				<Formsnap.Field {form} name="image">
					{#snippet children({ errors })}
						<Field.Field data-invalid={errors.length > 0 ? 'true' : undefined} class="gap-1">
							<Formsnap.Control>
								{#snippet children({ props })}
									<Field.Label for={props.id} class="text-[11px] font-medium">
										{t('createDialog.field.image.label')}
									</Field.Label>
									<Input
										{...props}
										bind:value={$formData.image}
										placeholder={t('createDialog.field.image.placeholder')}
										autocomplete="off"
										spellcheck={false}
										class="min-h-10 font-mono sm:min-h-0"
										disabled={isSubmitting}
									/>
								{/snippet}
							</Formsnap.Control>
							<Formsnap.FieldErrors>
								{#snippet children({ errors: fieldErrs })}
									<Field.Error
										class="text-[11px]"
										errors={fieldErrs.map((message) => ({
											message: formatValidationError(message)
										}))}
									/>
								{/snippet}
							</Formsnap.FieldErrors>
						</Field.Field>
					{/snippet}
				</Formsnap.Field>

				<Formsnap.Field {form} name="host_port">
					{#snippet children({ errors })}
						<Field.Field data-invalid={errors.length > 0 ? 'true' : undefined} class="gap-1">
							<Formsnap.Control>
								{#snippet children({ props })}
									<Field.Label for={props.id} class="text-[11px] font-medium">
										{t('createDialog.field.hostPort.label')}
									</Field.Label>
									<Input
										{...props}
										bind:value={$formData.host_port}
										inputmode="numeric"
										placeholder={t('createDialog.field.hostPort.placeholder')}
										class="min-h-10 font-mono tabular-nums sm:min-h-0"
										disabled={isSubmitting}
									/>
								{/snippet}
							</Formsnap.Control>
							<Formsnap.Description class="text-[11px] text-muted-foreground">
								{t('createDialog.field.hostPort.help')}
							</Formsnap.Description>
							<Formsnap.FieldErrors>
								{#snippet children({ errors: fieldErrs })}
									<Field.Error
										class="text-[11px]"
										errors={fieldErrs.map((message) => ({
											message: formatValidationError(message)
										}))}
									/>
								{/snippet}
							</Formsnap.FieldErrors>
						</Field.Field>
					{/snippet}
				</Formsnap.Field>
			</div>

			<div
				class="flex items-center justify-between gap-2 border border-border bg-background/60 px-2.5 py-2"
			>
				<div class="flex flex-col gap-0.5">
					<Field.Label for="create-instance-advanced" class="text-[11px] font-medium">
						{t('createDialog.advanced.label')}
					</Field.Label>
					<span class="text-[11px] text-muted-foreground">
						{t('createDialog.advanced.help')}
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
					<div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
						<Formsnap.Field {form} name="memory_mib">
							{#snippet children({ errors })}
								<Field.Field data-invalid={errors.length > 0 ? 'true' : undefined} class="gap-1">
									<Formsnap.Control>
										{#snippet children({ props })}
											<Field.Label for={props.id} class="text-[11px] font-medium">
												{t('createDialog.field.memory.label')}
											</Field.Label>
											<Input
												{...props}
												bind:value={$formData.memory_mib}
												inputmode="numeric"
												placeholder={t('createDialog.field.memory.placeholder')}
												class="min-h-10 font-mono tabular-nums sm:min-h-0"
												disabled={isSubmitting}
											/>
										{/snippet}
									</Formsnap.Control>
									<Formsnap.FieldErrors>
										{#snippet children({ errors: fieldErrs })}
											<Field.Error
												class="text-[11px]"
												errors={fieldErrs.map((message) => ({
													message: formatValidationError(message)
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
												{t('createDialog.field.cpus.label')}
											</Field.Label>
											<Input
												{...props}
												bind:value={$formData.cpus}
												inputmode="decimal"
												placeholder={t('createDialog.field.cpus.placeholder')}
												class="min-h-10 font-mono tabular-nums sm:min-h-0"
												disabled={isSubmitting}
											/>
										{/snippet}
									</Formsnap.Control>
									<Formsnap.FieldErrors>
										{#snippet children({ errors: fieldErrs })}
											<Field.Error
												class="text-[11px]"
												errors={fieldErrs.map((message) => ({
													message: formatValidationError(message)
												}))}
											/>
										{/snippet}
									</Formsnap.FieldErrors>
								</Field.Field>
							{/snippet}
						</Formsnap.Field>

						<Formsnap.Field {form} name="shm_mib">
							{#snippet children({ errors })}
								<Field.Field data-invalid={errors.length > 0 ? 'true' : undefined} class="gap-1">
									<Formsnap.Control>
										{#snippet children({ props })}
											<Field.Label for={props.id} class="text-[11px] font-medium">
												{t('createDialog.field.shm.label')}
											</Field.Label>
											<Input
												{...props}
												bind:value={$formData.shm_mib}
												inputmode="numeric"
												placeholder={t('createDialog.field.shm.placeholder')}
												class="min-h-10 font-mono tabular-nums sm:min-h-0"
												disabled={isSubmitting}
											/>
										{/snippet}
									</Formsnap.Control>
									<Formsnap.FieldErrors>
										{#snippet children({ errors: fieldErrs })}
											<Field.Error
												class="text-[11px]"
												errors={fieldErrs.map((message) => ({
													message: formatValidationError(message)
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
												{t('createDialog.field.pids.label')}
											</Field.Label>
											<Input
												{...props}
												bind:value={$formData.pids_limit}
												inputmode="numeric"
												placeholder={t('createDialog.field.pids.placeholder')}
												class="min-h-10 font-mono tabular-nums sm:min-h-0"
												disabled={isSubmitting}
											/>
										{/snippet}
									</Formsnap.Control>
									<Formsnap.FieldErrors>
										{#snippet children({ errors: fieldErrs })}
											<Field.Error
												class="text-[11px]"
												errors={fieldErrs.map((message) => ({
													message: formatValidationError(message)
												}))}
											/>
										{/snippet}
									</Formsnap.FieldErrors>
								</Field.Field>
							{/snippet}
						</Formsnap.Field>
					</div>

					<Formsnap.Field {form} name="data_dir">
						{#snippet children({ errors })}
							<Field.Field data-invalid={errors.length > 0 ? 'true' : undefined} class="gap-1">
								<Formsnap.Control>
									{#snippet children({ props })}
										<Field.Label for={props.id} class="text-[11px] font-medium">
											{t('createDialog.field.dataDir.label')}
										</Field.Label>
										<Input
											{...props}
											bind:value={$formData.data_dir}
											placeholder={t('createDialog.field.dataDir.placeholder')}
											autocomplete="off"
											spellcheck={false}
											class="font-mono"
											disabled={isSubmitting}
										/>
									{/snippet}
								</Formsnap.Control>
								<Formsnap.Description class="text-[11px] text-muted-foreground">
									{t('createDialog.field.dataDir.help')}
								</Formsnap.Description>
								<Formsnap.FieldErrors>
									{#snippet children({ errors: fieldErrs })}
										<Field.Error
											class="text-[11px]"
											errors={fieldErrs.map((message) => ({
												message: formatValidationError(message)
											}))}
										/>
									{/snippet}
								</Formsnap.FieldErrors>
							</Field.Field>
						{/snippet}
					</Formsnap.Field>

					<Formsnap.Field {form} name="env_text">
						{#snippet children({ errors })}
							<Field.Field data-invalid={errors.length > 0 ? 'true' : undefined} class="gap-1">
								<Formsnap.Control>
									{#snippet children({ props })}
										<Field.Label for={props.id} class="text-[11px] font-medium">
											{t('createDialog.field.env.label')}
										</Field.Label>
										<Textarea
											{...props}
											bind:value={$formData.env_text}
											rows={3}
											placeholder={t('createDialog.field.env.placeholder')}
											spellcheck={false}
											class="font-mono"
											disabled={isSubmitting}
										/>
									{/snippet}
								</Formsnap.Control>
								<Formsnap.Description class="text-[11px] text-muted-foreground">
									{t('createDialog.field.env.help')}
								</Formsnap.Description>
								<Formsnap.FieldErrors>
									{#snippet children({ errors: fieldErrs })}
										<Field.Error
											class="text-[11px]"
											errors={fieldErrs.map((message) => ({
												message: formatValidationError(message)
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
						? t('createDialog.errorTitleWithCode', { code: apiError.code })
						: t('createDialog.errorTitle')}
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
					disabled={isSubmitting || nodes.length === 0}
				>
					{#if isSubmitting}
						<Spinner class="size-3" />
						<span>{t('createDialog.submitting')}</span>
					{:else}
						<PlusIcon class="size-3" />
						<span>{t('createDialog.submit')}</span>
					{/if}
				</Button>
			</Dialog.Footer>
		</form>
	</Dialog.Content>
</Dialog.Root>
