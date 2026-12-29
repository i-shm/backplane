<script lang="ts">
	import BoldIcon from '@lucide/svelte/icons/bold';
	import ItalicIcon from '@lucide/svelte/icons/italic';
	import SearchIcon from '@lucide/svelte/icons/search';
	import UnderlineIcon from '@lucide/svelte/icons/underline';
	import { Button } from '$lib/components/ui/button/index.js';
	import * as ButtonGroup from '$lib/components/ui/button-group/index.js';
	import { Checkbox } from '$lib/components/ui/checkbox/index.js';
	import * as Field from '$lib/components/ui/field/index.js';
	import { Input } from '$lib/components/ui/input/index.js';
	import * as InputGroup from '$lib/components/ui/input-group/index.js';
	import * as InputOTP from '$lib/components/ui/input-otp/index.js';
	import { Label } from '$lib/components/ui/label/index.js';
	import * as NativeSelect from '$lib/components/ui/native-select/index.js';
	import * as RadioGroup from '$lib/components/ui/radio-group/index.js';
	import * as Select from '$lib/components/ui/select/index.js';
	import { Slider } from '$lib/components/ui/slider/index.js';
	import { Switch } from '$lib/components/ui/switch/index.js';
	import { Textarea } from '$lib/components/ui/textarea/index.js';
	import { Toggle } from '$lib/components/ui/toggle/index.js';
	import * as ToggleGroup from '$lib/components/ui/toggle-group/index.js';

	let clickCount = $state(0);
	let checked = $state(true);
	let indeterminate = $state(false);
	let nodeName = $state('node-linux-01');
	let searchQuery = $state('hermes-prod');
	let otpValue = $state('482910');
	let nativeTier = $state('tier1');
	let radioMode = $state('never');
	let selectRegion = $state('ap-east-1');
	let cpuLimit = $state(60);
	let switchEnabled = $state(true);
	let notes = $state('Rootless Podman host running Hermes containers.');
	let togglePressed = $state(false);
	let toggleGroupValue = $state('bold');
	let fieldHostname = $state('agent-01.example.internal');
	let showFieldError = $state(false);
</script>

<div class="grid grid-cols-1 gap-4 lg:grid-cols-2">
	<!-- 1. button -->
	<section id="component-button" data-component="button" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">button</h3>
			<span class="font-mono text-[11px] text-muted-foreground">clicks: {clickCount}</span>
		</div>
		<div class="flex flex-wrap items-center gap-2">
			<Button onclick={() => (clickCount += 1)}>Default</Button>
			<Button variant="secondary" onclick={() => (clickCount += 1)}>Secondary</Button>
			<Button variant="outline" onclick={() => (clickCount += 1)}>Outline</Button>
			<Button variant="ghost" onclick={() => (clickCount += 1)}>Ghost</Button>
			<Button variant="destructive" onclick={() => (clickCount += 1)}>Destructive</Button>
			<Button variant="link" onclick={() => (clickCount += 1)}>Link</Button>
			<Button size="sm" variant="outline">Small</Button>
			<Button size="xs" variant="outline">XS</Button>
		</div>
	</section>

	<!-- 2. button-group -->
	<section
		id="component-button-group"
		data-component="button-group"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">button-group</h3>
			<span class="font-mono text-[11px] text-muted-foreground">grouped controls</span>
		</div>
		<div class="flex flex-wrap items-center gap-3">
			<ButtonGroup.Root>
				<ButtonGroup.Text>Window</ButtonGroup.Text>
				<Button variant="outline">15m</Button>
				<ButtonGroup.Separator />
				<Button variant="outline">1h</Button>
				<ButtonGroup.Separator />
				<Button variant="outline">24h</Button>
			</ButtonGroup.Root>
		</div>
	</section>

	<!-- 3. checkbox -->
	<section
		id="component-checkbox"
		data-component="checkbox"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">checkbox</h3>
			<span class="font-mono text-[11px] text-muted-foreground">
				{indeterminate ? 'indeterminate' : checked ? 'checked' : 'unchecked'}
			</span>
		</div>
		<div class="flex flex-wrap items-center gap-4">
			<div class="flex items-center gap-2">
				<Checkbox id="catalog-checkbox-main" bind:checked bind:indeterminate />
				<Label for="catalog-checkbox-main">Verify TLS certificate</Label>
			</div>
			<Button
				variant="outline"
				size="xs"
				onclick={() => {
					indeterminate = !indeterminate;
				}}
			>
				Toggle indeterminate
			</Button>
		</div>
	</section>

	<!-- 4. field -->
	<section id="component-field" data-component="field" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">field</h3>
			<Button
				variant="outline"
				size="xs"
				onclick={() => {
					showFieldError = !showFieldError;
				}}
			>
				{showFieldError ? 'Clear error' : 'Simulate error'}
			</Button>
		</div>
		<Field.Set>
			<Field.Legend variant="label">Node Endpoint</Field.Legend>
			<Field.Group class="gap-3">
				<Field.Field data-invalid={showFieldError || undefined}>
					<Field.Label for="catalog-field-host">Hostname</Field.Label>
					<Field.Content>
						<Input
							id="catalog-field-host"
							bind:value={fieldHostname}
							aria-invalid={showFieldError}
						/>
						<Field.Description>First-level subdomain under platform zone.</Field.Description>
						{#if showFieldError}
							<Field.Error errors={[{ message: 'Hostname must be a valid DNS label.' }]} />
						{/if}
					</Field.Content>
				</Field.Field>
			</Field.Group>
		</Field.Set>
	</section>

	<!-- 5. input -->
	<section id="component-input" data-component="input" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">input</h3>
			<span class="font-mono text-[11px] text-muted-foreground">{nodeName}</span>
		</div>
		<div class="flex flex-col gap-2">
			<Input bind:value={nodeName} placeholder="Node name" aria-label="Sample node name" />
			<Input disabled value="read-only-value" aria-label="Disabled input" />
		</div>
	</section>

	<!-- 6. input-group -->
	<section
		id="component-input-group"
		data-component="input-group"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">input-group</h3>
			<span class="font-mono text-[11px] text-muted-foreground">{searchQuery}</span>
		</div>
		<InputGroup.Root>
			<InputGroup.Addon>
				<SearchIcon />
			</InputGroup.Addon>
			<InputGroup.Input bind:value={searchQuery} placeholder="Search containers..." />
			<InputGroup.Addon align="inline-end">
				<InputGroup.Text>podman</InputGroup.Text>
				<InputGroup.Button onclick={() => (searchQuery = '')}>Clear</InputGroup.Button>
			</InputGroup.Addon>
		</InputGroup.Root>
	</section>

	<!-- 7. input-otp -->
	<section
		id="component-input-otp"
		data-component="input-otp"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">input-otp</h3>
			<span class="font-mono text-[11px] text-muted-foreground">code: {otpValue || '—'}</span>
		</div>
		<InputOTP.Root maxlength={6} bind:value={otpValue}>
			{#snippet children({ cells })}
				<InputOTP.Group>
					{#each cells.slice(0, 3) as cell, idx (idx)}
						<InputOTP.Slot {cell} />
					{/each}
				</InputOTP.Group>
				<InputOTP.Separator />
				<InputOTP.Group>
					{#each cells.slice(3, 6) as cell, idx (idx)}
						<InputOTP.Slot {cell} />
					{/each}
				</InputOTP.Group>
			{/snippet}
		</InputOTP.Root>
	</section>

	<!-- 8. label -->
	<section id="component-label" data-component="label" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">label</h3>
			<span class="font-mono text-[11px] text-muted-foreground">accessible pair</span>
		</div>
		<div class="flex flex-col gap-1.5">
			<Label for="catalog-label-target">Podman Socket Path</Label>
			<Input id="catalog-label-target" value="/run/user/1000/podman/podman.sock" readonly />
		</div>
	</section>

	<!-- 9. native-select -->
	<section
		id="component-native-select"
		data-component="native-select"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">native-select</h3>
			<span class="font-mono text-[11px] text-muted-foreground">
				catalog-only · {nativeTier}
			</span>
		</div>
		<div class="flex flex-col gap-1.5">
			<NativeSelect.Root bind:value={nativeTier} aria-label="Native select catalog preview">
				<NativeSelect.OptGroup label="Support Tiers">
					<NativeSelect.Option value="tier1">Tier 1 (Linux / macOS)</NativeSelect.Option>
					<NativeSelect.Option value="tier2">Tier 2 (Windows / FreeBSD)</NativeSelect.Option>
				</NativeSelect.OptGroup>
			</NativeSelect.Root>
			<p class="text-[11px] text-muted-foreground">
				Rendered in catalog only; business routes use shadcn Select or Popover + Command.
			</p>
		</div>
	</section>

	<!-- 10. radio-group -->
	<section
		id="component-radio-group"
		data-component="radio-group"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">radio-group</h3>
			<span class="font-mono text-[11px] text-muted-foreground">policy: {radioMode}</span>
		</div>
		<RadioGroup.Root bind:value={radioMode} class="gap-2">
			<div class="flex items-center gap-2">
				<RadioGroup.Item value="never" id="rg-never" />
				<Label for="rg-never">never (default off)</Label>
			</div>
			<div class="flex items-center gap-2">
				<RadioGroup.Item value="read_only" id="rg-readonly" />
				<Label for="rg-readonly">read_only</Label>
			</div>
			<div class="flex items-center gap-2">
				<RadioGroup.Item value="act" id="rg-act" />
				<Label for="rg-act">act (audited)</Label>
			</div>
		</RadioGroup.Root>
	</section>

	<!-- 11. select -->
	<section id="component-select" data-component="select" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">select</h3>
			<span class="font-mono text-[11px] text-muted-foreground">{selectRegion}</span>
		</div>
		<Select.Root type="single" bind:value={selectRegion}>
			<Select.Trigger class="w-48" aria-label="Select region">
				<span>{selectRegion}</span>
			</Select.Trigger>
			<Select.Content>
				<Select.Group>
					<Select.Label>Regions</Select.Label>
					<Select.Item value="ap-east-1" label="ap-east-1">ap-east-1</Select.Item>
					<Select.Item value="us-west-2" label="us-west-2">us-west-2</Select.Item>
					<Select.Item value="eu-central-1" label="eu-central-1">eu-central-1</Select.Item>
				</Select.Group>
			</Select.Content>
		</Select.Root>
	</section>

	<!-- 12. slider -->
	<section id="component-slider" data-component="slider" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">slider</h3>
			<span class="font-mono text-[11px] text-muted-foreground tabular-nums">{cpuLimit}%</span>
		</div>
		<div class="py-2">
			<Slider type="single" bind:value={cpuLimit} min={0} max={100} step={5} />
		</div>
	</section>

	<!-- 13. switch -->
	<section id="component-switch" data-component="switch" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">switch</h3>
			<span class="font-mono text-[11px] text-muted-foreground">
				{switchEnabled ? 'enabled' : 'disabled'}
			</span>
		</div>
		<div class="flex items-center gap-2">
			<Switch id="catalog-switch" bind:checked={switchEnabled} />
			<Label for="catalog-switch">Enable stale node marking (30s threshold)</Label>
		</div>
	</section>

	<!-- 14. textarea -->
	<section
		id="component-textarea"
		data-component="textarea"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">textarea</h3>
			<span class="font-mono text-[11px] text-muted-foreground tabular-nums">
				{notes.length} chars
			</span>
		</div>
		<Textarea bind:value={notes} rows={3} aria-label="Sample operator note" />
	</section>

	<!-- 15. toggle -->
	<section id="component-toggle" data-component="toggle" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">toggle</h3>
			<span class="font-mono text-[11px] text-muted-foreground">
				{togglePressed ? 'pressed' : 'idle'}
			</span>
		</div>
		<Toggle variant="outline" bind:pressed={togglePressed} aria-label="Toggle monospace">
			<BoldIcon class="size-3.5" />
			<span>Pin stale nodes</span>
		</Toggle>
	</section>

	<!-- 16. toggle-group -->
	<section
		id="component-toggle-group"
		data-component="toggle-group"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">toggle-group</h3>
			<span class="font-mono text-[11px] text-muted-foreground">{toggleGroupValue || 'none'}</span>
		</div>
		<ToggleGroup.Root type="single" variant="outline" bind:value={toggleGroupValue}>
			<ToggleGroup.Item value="bold" aria-label="Bold">
				<BoldIcon class="size-3.5" />
			</ToggleGroup.Item>
			<ToggleGroup.Item value="italic" aria-label="Italic">
				<ItalicIcon class="size-3.5" />
			</ToggleGroup.Item>
			<ToggleGroup.Item value="underline" aria-label="Underline">
				<UnderlineIcon class="size-3.5" />
			</ToggleGroup.Item>
		</ToggleGroup.Root>
	</section>
</div>
