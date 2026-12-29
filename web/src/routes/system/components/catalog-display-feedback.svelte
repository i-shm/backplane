<script lang="ts">
	import AlertCircleIcon from '@lucide/svelte/icons/alert-circle';
	import ChevronsUpDownIcon from '@lucide/svelte/icons/chevrons-up-down';
	import InboxIcon from '@lucide/svelte/icons/inbox';
	import ServerIcon from '@lucide/svelte/icons/server';
	import { toast } from 'svelte-sonner';
	import * as Accordion from '$lib/components/ui/accordion/index.js';
	import * as Alert from '$lib/components/ui/alert/index.js';
	import { AspectRatio } from '$lib/components/ui/aspect-ratio/index.js';
	import * as Avatar from '$lib/components/ui/avatar/index.js';
	import { Badge } from '$lib/components/ui/badge/index.js';
	import { Button } from '$lib/components/ui/button/index.js';
	import * as Card from '$lib/components/ui/card/index.js';
	import * as Collapsible from '$lib/components/ui/collapsible/index.js';
	import * as Empty from '$lib/components/ui/empty/index.js';
	import * as Item from '$lib/components/ui/item/index.js';
	import * as Kbd from '$lib/components/ui/kbd/index.js';
	import { Progress } from '$lib/components/ui/progress/index.js';
	import { Separator } from '$lib/components/ui/separator/index.js';
	import { Skeleton } from '$lib/components/ui/skeleton/index.js';
	import { Toaster as SonnerToaster } from '$lib/components/ui/sonner/index.js';
	import { Spinner } from '$lib/components/ui/spinner/index.js';

	let collapsibleOpen = $state(false);
	let progressValue = $state(65);
	let toastCounter = $state(0);

	function triggerToast() {
		toastCounter += 1;
		toast.success(`Heartbeat sample #${toastCounter} accepted`, {
			toasterId: 'catalog-sonner',
			description: 'Local catalog notification (no network call).'
		});
	}
</script>

<SonnerToaster id="catalog-sonner" />

<div class="grid grid-cols-1 gap-4 lg:grid-cols-2">
	<!-- 17. accordion -->
	<section
		id="component-accordion"
		data-component="accordion"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">accordion</h3>
			<span class="font-mono text-[11px] text-muted-foreground">single collapsible</span>
		</div>
		<Accordion.Root type="single" value="item-1">
			<Accordion.Item value="item-1">
				<Accordion.Trigger>Linux Tier 1 requirements</Accordion.Trigger>
				<Accordion.Content>
					Rootless Podman Unix socket and systemd user units with lingering enabled.
				</Accordion.Content>
			</Accordion.Item>
			<Accordion.Item value="item-2">
				<Accordion.Trigger>macOS Tier 1 notes</Accordion.Trigger>
				<Accordion.Content>
					Native macOS agent talking to Podman machine Linux VM and launchd user agents.
				</Accordion.Content>
			</Accordion.Item>
		</Accordion.Root>
	</section>

	<!-- 18. alert -->
	<section id="component-alert" data-component="alert" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">alert</h3>
			<span class="font-mono text-[11px] text-muted-foreground">default + destructive</span>
		</div>
		<div class="flex flex-col gap-2">
			<Alert.Root>
				<AlertCircleIcon />
				<Alert.Title>Read-only Phase 1</Alert.Title>
				<Alert.Description>Lifecycle mutations arrive in Phase 2.</Alert.Description>
			</Alert.Root>
			<Alert.Root variant="destructive">
				<AlertCircleIcon />
				<Alert.Title>Stale heartbeat detected</Alert.Title>
				<Alert.Description>Node offline for more than 30 seconds.</Alert.Description>
			</Alert.Root>
		</div>
	</section>

	<!-- 19. aspect-ratio -->
	<section
		id="component-aspect-ratio"
		data-component="aspect-ratio"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">aspect-ratio</h3>
			<span class="font-mono text-[11px] text-muted-foreground">16:9</span>
		</div>
		<div class="max-w-64">
			<AspectRatio ratio={16 / 9} class="flex items-center justify-center border border-border bg-muted">
				<span class="font-mono text-[11px] text-muted-foreground">16 / 9 viewport frame</span>
			</AspectRatio>
		</div>
	</section>

	<!-- 20. avatar -->
	<section id="component-avatar" data-component="avatar" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">avatar</h3>
			<span class="font-mono text-[11px] text-muted-foreground">fallback + group</span>
		</div>
		<div class="flex items-center gap-4">
			<Avatar.Root>
				<Avatar.Fallback>BP</Avatar.Fallback>
				<Avatar.Badge />
			</Avatar.Root>
			<Avatar.Group>
				<Avatar.Root>
					<Avatar.Fallback>N1</Avatar.Fallback>
				</Avatar.Root>
				<Avatar.Root>
					<Avatar.Fallback>N2</Avatar.Fallback>
				</Avatar.Root>
				<Avatar.GroupCount>+3</Avatar.GroupCount>
			</Avatar.Group>
		</div>
	</section>

	<!-- 21. badge -->
	<section id="component-badge" data-component="badge" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">badge</h3>
			<span class="font-mono text-[11px] text-muted-foreground">variants</span>
		</div>
		<div class="flex flex-wrap items-center gap-2">
			<Badge>Default</Badge>
			<Badge variant="secondary">Secondary</Badge>
			<Badge variant="outline">Outline</Badge>
			<Badge variant="destructive">Destructive</Badge>
			<Badge variant="ghost">Ghost</Badge>
		</div>
	</section>

	<!-- 22. card -->
	<section id="component-card" data-component="card" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">card</h3>
			<span class="font-mono text-[11px] text-muted-foreground">header / content / footer</span>
		</div>
		<Card.Root size="sm">
			<Card.Header>
				<Card.Title>node-linux-01</Card.Title>
				<Card.Description>x86_64 · Tier 1 · rootless Podman</Card.Description>
				<Card.Action>
					<Badge variant="outline">online</Badge>
				</Card.Action>
			</Card.Header>
			<Card.Content>
				<p class="text-xs text-muted-foreground">8 vCPU · 32 GiB RAM · 4 running instances</p>
			</Card.Content>
			<Card.Footer class="text-[11px] text-muted-foreground">
				Last heartbeat 6s ago
			</Card.Footer>
		</Card.Root>
	</section>

	<!-- 23. collapsible -->
	<section
		id="component-collapsible"
		data-component="collapsible"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">collapsible</h3>
			<span class="font-mono text-[11px] text-muted-foreground">
				{collapsibleOpen ? 'open' : 'closed'}
			</span>
		</div>
		<Collapsible.Root bind:open={collapsibleOpen} class="space-y-2">
			<div class="flex items-center justify-between border border-border px-2.5 py-1.5">
				<span class="text-xs font-medium">Node capabilities (3)</span>
				<Collapsible.Trigger>
					{#snippet child({ props })}
						<Button variant="ghost" size="icon-xs" {...props}>
							<ChevronsUpDownIcon class="size-3.5" />
							<span class="sr-only">Toggle details</span>
						</Button>
					{/snippet}
				</Collapsible.Trigger>
			</div>
			<Collapsible.Content class="space-y-1 border border-border bg-muted/40 p-2 font-mono text-[11px]">
				<div>podman.rest.unix_socket</div>
				<div>systemd.user.quadlet</div>
				<div>ingress.cloudflared</div>
			</Collapsible.Content>
		</Collapsible.Root>
	</section>

	<!-- 24. empty -->
	<section id="component-empty" data-component="empty" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">empty</h3>
			<span class="font-mono text-[11px] text-muted-foreground">empty state</span>
		</div>
		<Empty.Root class="border border-dashed border-border p-4">
			<Empty.Header>
				<Empty.Media variant="icon">
					<InboxIcon />
				</Empty.Media>
				<Empty.Title>No containers reported</Empty.Title>
				<Empty.Description>Waiting for first agent heartbeat.</Empty.Description>
			</Empty.Header>
			<Empty.Content>
				<Button variant="outline" size="xs">View setup docs</Button>
			</Empty.Content>
		</Empty.Root>
	</section>

	<!-- 25. item -->
	<section id="component-item" data-component="item" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">item</h3>
			<span class="font-mono text-[11px] text-muted-foreground">item group</span>
		</div>
		<Item.Group class="border border-border">
			<Item.Root size="sm">
				<Item.Media variant="icon">
					<ServerIcon class="size-3.5" />
				</Item.Media>
				<Item.Content>
					<Item.Title>hermes-alice</Item.Title>
					<Item.Description>node-linux-01 · port 9120/tcp</Item.Description>
				</Item.Content>
				<Item.Actions>
					<Badge variant="outline">running</Badge>
				</Item.Actions>
			</Item.Root>
			<Item.Separator />
			<Item.Root size="sm">
				<Item.Media variant="icon">
					<ServerIcon class="size-3.5" />
				</Item.Media>
				<Item.Content>
					<Item.Title>hermes-bob</Item.Title>
					<Item.Description>node-macos-01 · port 9120/tcp</Item.Description>
				</Item.Content>
				<Item.Actions>
					<Badge variant="secondary">stopped</Badge>
				</Item.Actions>
			</Item.Root>
		</Item.Group>
	</section>

	<!-- 26. kbd -->
	<section id="component-kbd" data-component="kbd" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">kbd</h3>
			<span class="font-mono text-[11px] text-muted-foreground">shortcuts</span>
		</div>
		<div class="flex flex-wrap items-center gap-4 text-xs text-muted-foreground">
			<span class="inline-flex items-center gap-1.5">
				Toggle sidebar
				<Kbd.Group>
					<Kbd.Root>⌘</Kbd.Root>
					<Kbd.Root>B</Kbd.Root>
				</Kbd.Group>
			</span>
			<span class="inline-flex items-center gap-1.5">
				Command palette
				<Kbd.Group>
					<Kbd.Root>⌘</Kbd.Root>
					<Kbd.Root>K</Kbd.Root>
				</Kbd.Group>
			</span>
		</div>
	</section>

	<!-- 27. progress -->
	<section
		id="component-progress"
		data-component="progress"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">progress</h3>
			<span class="font-mono text-[11px] text-muted-foreground tabular-nums">
				{progressValue}%
			</span>
		</div>
		<div class="flex flex-col gap-2">
			<Progress value={progressValue} max={100} />
			<div class="flex items-center gap-2">
				<Button
					variant="outline"
					size="xs"
					onclick={() => (progressValue = Math.max(0, progressValue - 15))}
				>
					-15%
				</Button>
				<Button
					variant="outline"
					size="xs"
					onclick={() => (progressValue = Math.min(100, progressValue + 15))}
				>
					+15%
				</Button>
			</div>
		</div>
	</section>

	<!-- 28. separator -->
	<section
		id="component-separator"
		data-component="separator"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">separator</h3>
			<span class="font-mono text-[11px] text-muted-foreground">horizontal + vertical</span>
		</div>
		<div class="flex flex-col gap-2 text-xs">
			<div>Control plane inventory</div>
			<Separator />
			<div class="flex h-5 items-center gap-3">
				<span>Nodes</span>
				<Separator orientation="vertical" />
				<span>Instances</span>
				<Separator orientation="vertical" />
				<span>OpenAPI</span>
			</div>
		</div>
	</section>

	<!-- 29. skeleton -->
	<section
		id="component-skeleton"
		data-component="skeleton"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">skeleton</h3>
			<span class="font-mono text-[11px] text-muted-foreground">loading placeholders</span>
		</div>
		<div class="flex flex-col gap-2">
			<Skeleton class="h-4 w-40" />
			<Skeleton class="h-7 w-full" />
			<Skeleton class="h-7 w-4/5" />
		</div>
	</section>

	<!-- 30. sonner -->
	<section id="component-sonner" data-component="sonner" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">sonner</h3>
			<span class="font-mono text-[11px] text-muted-foreground">sent: {toastCounter}</span>
		</div>
		<div class="flex items-center gap-2">
			<Button variant="outline" size="sm" onclick={triggerToast}>Emit sample toast</Button>
		</div>
	</section>

	<!-- 31. spinner -->
	<section
		id="component-spinner"
		data-component="spinner"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">spinner</h3>
			<span class="font-mono text-[11px] text-muted-foreground">inline indicator</span>
		</div>
		<div class="flex items-center gap-3 text-xs text-muted-foreground">
			<Spinner class="size-4" />
			<span>Syncing fleet snapshot...</span>
		</div>
	</section>
</div>
