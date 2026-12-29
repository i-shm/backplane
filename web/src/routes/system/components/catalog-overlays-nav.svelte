<script lang="ts">
	import LayoutGridIcon from '@lucide/svelte/icons/layout-grid';
	import ServerIcon from '@lucide/svelte/icons/server';
	import TerminalIcon from '@lucide/svelte/icons/terminal';
	import * as AlertDialog from '$lib/components/ui/alert-dialog/index.js';
	import * as Breadcrumb from '$lib/components/ui/breadcrumb/index.js';
	import { Button } from '$lib/components/ui/button/index.js';
	import * as Command from '$lib/components/ui/command/index.js';
	import * as ContextMenu from '$lib/components/ui/context-menu/index.js';
	import * as Dialog from '$lib/components/ui/dialog/index.js';
	import * as Drawer from '$lib/components/ui/drawer/index.js';
	import * as DropdownMenu from '$lib/components/ui/dropdown-menu/index.js';
	import * as HoverCard from '$lib/components/ui/hover-card/index.js';
	import * as Menubar from '$lib/components/ui/menubar/index.js';
	import * as NavigationMenu from '$lib/components/ui/navigation-menu/index.js';
	import * as Pagination from '$lib/components/ui/pagination/index.js';
	import * as Popover from '$lib/components/ui/popover/index.js';
	import * as Sheet from '$lib/components/ui/sheet/index.js';
	import * as Sidebar from '$lib/components/ui/sidebar/index.js';
	import * as Tooltip from '$lib/components/ui/tooltip/index.js';

	let alertDialogOpen = $state(false);
	let alertConfirmedCount = $state(0);
	let dialogOpen = $state(false);
	let drawerOpen = $state(false);
	let sheetOpen = $state(false);
	let commandDialogOpen = $state(false);
	let selectedCommand = $state('none');
	let menuShowOffline = $state(true);
	let currentPage = $state(1);
</script>

<div class="grid grid-cols-1 gap-4 lg:grid-cols-2">
	<!-- 32. alert-dialog -->
	<section
		id="component-alert-dialog"
		data-component="alert-dialog"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">alert-dialog</h3>
			<span class="font-mono text-[11px] text-muted-foreground">
				confirmed: {alertConfirmedCount}
			</span>
		</div>
		<Button variant="outline" size="sm" onclick={() => (alertDialogOpen = true)}>
			Open Alert Dialog
		</Button>
		{#if alertDialogOpen}
			<AlertDialog.Root bind:open={alertDialogOpen}>
				<AlertDialog.Content>
					<AlertDialog.Header>
						<AlertDialog.Title>Confirm local simulation?</AlertDialog.Title>
						<AlertDialog.Description>
							This dialog demonstrates deterministic close handling with local state only.
						</AlertDialog.Description>
					</AlertDialog.Header>
					<AlertDialog.Footer>
						<AlertDialog.Cancel onclick={() => (alertDialogOpen = false)}>
							Cancel
						</AlertDialog.Cancel>
						<AlertDialog.Action
							onclick={() => {
								alertConfirmedCount += 1;
								alertDialogOpen = false;
							}}
						>
							Confirm
						</AlertDialog.Action>
					</AlertDialog.Footer>
				</AlertDialog.Content>
			</AlertDialog.Root>
		{/if}
	</section>

	<!-- 33. breadcrumb -->
	<section
		id="component-breadcrumb"
		data-component="breadcrumb"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">breadcrumb</h3>
			<span class="font-mono text-[11px] text-muted-foreground">navigation trail</span>
		</div>
		<Breadcrumb.Root>
			<Breadcrumb.List>
				<Breadcrumb.Item>
					<Breadcrumb.Link href="/">Fleet</Breadcrumb.Link>
				</Breadcrumb.Item>
				<Breadcrumb.Separator />
				<Breadcrumb.Item>
					<Breadcrumb.Ellipsis />
				</Breadcrumb.Item>
				<Breadcrumb.Separator />
				<Breadcrumb.Item>
					<Breadcrumb.Page>hermes-alice</Breadcrumb.Page>
				</Breadcrumb.Item>
			</Breadcrumb.List>
		</Breadcrumb.Root>
	</section>

	<!-- 34. command -->
	<section id="component-command" data-component="command" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">command</h3>
			<span class="font-mono text-[11px] text-muted-foreground">last: {selectedCommand}</span>
		</div>
		<div class="flex flex-col gap-2">
			<Command.Root class="border border-border">
				<Command.Input placeholder="Filter commands..." />
				<Command.List class="max-h-32">
					<Command.Empty>No matching command.</Command.Empty>
					<Command.Group heading="Views">
						<Command.Item onSelect={() => (selectedCommand = 'fleet')}>
							<LayoutGridIcon />
							<span>Open Fleet</span>
							<Command.Shortcut>G F</Command.Shortcut>
						</Command.Item>
						<Command.Item onSelect={() => (selectedCommand = 'nodes')}>
							<ServerIcon />
							<span>Inspect Nodes</span>
							<Command.Shortcut>G N</Command.Shortcut>
						</Command.Item>
					</Command.Group>
					<Command.Separator />
					<Command.Group heading="Diagnostics">
						<Command.Item onSelect={() => (selectedCommand = 'openapi')}>
							<TerminalIcon />
							<span>OpenAPI Contract</span>
						</Command.Item>
					</Command.Group>
				</Command.List>
			</Command.Root>
			<div>
				<Button variant="outline" size="xs" onclick={() => (commandDialogOpen = true)}>
					Open Command Dialog
				</Button>
			</div>
			<Command.Dialog bind:open={commandDialogOpen}>
				<Command.Input placeholder="Jump to resource..." />
				<Command.List>
					<Command.Empty>No results.</Command.Empty>
					<Command.Group heading="Routes">
						<Command.Item
							onSelect={() => {
								selectedCommand = 'dialog:fleet';
								commandDialogOpen = false;
							}}
						>
							Fleet Overview
						</Command.Item>
					</Command.Group>
				</Command.List>
			</Command.Dialog>
		</div>
	</section>

	<!-- 35. context-menu -->
	<section
		id="component-context-menu"
		data-component="context-menu"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">context-menu</h3>
			<span class="font-mono text-[11px] text-muted-foreground">right-click target</span>
		</div>
		<ContextMenu.Root>
			<ContextMenu.Trigger
				class="flex h-20 w-full items-center justify-center border border-dashed border-border text-xs text-muted-foreground"
			>
				Right-click here for context menu
			</ContextMenu.Trigger>
			<ContextMenu.Content>
				<ContextMenu.Item>Inspect node metadata</ContextMenu.Item>
				<ContextMenu.Item>Copy instance ID</ContextMenu.Item>
				<ContextMenu.Separator />
				<ContextMenu.Item>
					Refresh snapshot
					<ContextMenu.Shortcut>R</ContextMenu.Shortcut>
				</ContextMenu.Item>
			</ContextMenu.Content>
		</ContextMenu.Root>
	</section>

	<!-- 36. dialog -->
	<section id="component-dialog" data-component="dialog" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">dialog</h3>
			<span class="font-mono text-[11px] text-muted-foreground">modal surface</span>
		</div>
		<Dialog.Root bind:open={dialogOpen}>
			<Dialog.Trigger>
				{#snippet child({ props })}
					<Button variant="outline" size="sm" {...props}>Open Dialog</Button>
				{/snippet}
			</Dialog.Trigger>
			<Dialog.Content>
				<Dialog.Header>
					<Dialog.Title>Node Heartbeat Contract</Dialog.Title>
					<Dialog.Description>
						Agents report host facts, platform capabilities, and discovered containers via POST
						/api/v1/agents/heartbeat.
					</Dialog.Description>
				</Dialog.Header>
				<Dialog.Footer>
					<Dialog.Close>
						{#snippet child({ props })}
							<Button variant="outline" size="sm" {...props}>Close</Button>
						{/snippet}
					</Dialog.Close>
				</Dialog.Footer>
			</Dialog.Content>
		</Dialog.Root>
	</section>

	<!-- 37. drawer -->
	<section id="component-drawer" data-component="drawer" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">drawer</h3>
			<span class="font-mono text-[11px] text-muted-foreground">vaul-svelte</span>
		</div>
		<Drawer.Root bind:open={drawerOpen}>
			<Drawer.Trigger>
				{#snippet child({ props })}
					<Button variant="outline" size="sm" {...props}>Open Drawer</Button>
				{/snippet}
			</Drawer.Trigger>
			<Drawer.Content>
				<Drawer.Header>
					<Drawer.Title>Platform Tier Summary</Drawer.Title>
					<Drawer.Description>
						Tier 1: Linux and macOS. Tier 2: Windows and FreeBSD.
					</Drawer.Description>
				</Drawer.Header>
				<Drawer.Footer>
					<Drawer.Close>
						{#snippet child({ props })}
							<Button variant="outline" size="sm" {...props}>Dismiss</Button>
						{/snippet}
					</Drawer.Close>
				</Drawer.Footer>
			</Drawer.Content>
		</Drawer.Root>
	</section>

	<!-- 38. dropdown-menu -->
	<section
		id="component-dropdown-menu"
		data-component="dropdown-menu"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">dropdown-menu</h3>
			<span class="font-mono text-[11px] text-muted-foreground">
				offline: {menuShowOffline ? 'shown' : 'hidden'}
			</span>
		</div>
		<DropdownMenu.Root>
			<DropdownMenu.Trigger>
				{#snippet child({ props })}
					<Button variant="outline" size="sm" {...props}>View Options</Button>
				{/snippet}
			</DropdownMenu.Trigger>
			<DropdownMenu.Content>
				<DropdownMenu.Group>
					<DropdownMenu.Label>Display</DropdownMenu.Label>
					<DropdownMenu.CheckboxItem bind:checked={menuShowOffline}>
						Show offline nodes
					</DropdownMenu.CheckboxItem>
				</DropdownMenu.Group>
				<DropdownMenu.Separator />
				<DropdownMenu.Item>
					Copy fleet JSON
					<DropdownMenu.Shortcut>⇧C</DropdownMenu.Shortcut>
				</DropdownMenu.Item>
			</DropdownMenu.Content>
		</DropdownMenu.Root>
	</section>

	<!-- 39. hover-card -->
	<section
		id="component-hover-card"
		data-component="hover-card"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">hover-card</h3>
			<span class="font-mono text-[11px] text-muted-foreground">hover preview</span>
		</div>
		<HoverCard.Root>
			<HoverCard.Trigger
				href="#component-hover-card"
				class="font-mono text-xs underline underline-offset-2"
			>
				node-linux-01
			</HoverCard.Trigger>
			<HoverCard.Content class="w-64">
				<div class="space-y-1 text-xs">
					<p class="font-semibold">node-linux-01</p>
					<p class="text-muted-foreground">
						Linux x86_64 · Tier 1 · rootless Podman · systemd-user
					</p>
				</div>
			</HoverCard.Content>
		</HoverCard.Root>
	</section>

	<!-- 40. menubar -->
	<section id="component-menubar" data-component="menubar" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">menubar</h3>
			<span class="font-mono text-[11px] text-muted-foreground">application bar</span>
		</div>
		<Menubar.Root>
			<Menubar.Menu>
				<Menubar.Trigger>Fleet</Menubar.Trigger>
				<Menubar.Content>
					<Menubar.Item>
						Refresh snapshot
						<Menubar.Shortcut>⌘R</Menubar.Shortcut>
					</Menubar.Item>
					<Menubar.Separator />
					<Menubar.Item>Export OpenAPI</Menubar.Item>
				</Menubar.Content>
			</Menubar.Menu>
			<Menubar.Menu>
				<Menubar.Trigger>View</Menubar.Trigger>
				<Menubar.Content>
					<Menubar.Item>Compact density</Menubar.Item>
					<Menubar.Item>Show platform tiers</Menubar.Item>
				</Menubar.Content>
			</Menubar.Menu>
		</Menubar.Root>
	</section>

	<!-- 41. navigation-menu -->
	<section
		id="component-navigation-menu"
		data-component="navigation-menu"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">navigation-menu</h3>
			<span class="font-mono text-[11px] text-muted-foreground">horizontal nav</span>
		</div>
		<NavigationMenu.Root viewport={false}>
			<NavigationMenu.List>
				<NavigationMenu.Item>
					<NavigationMenu.Trigger>Inventory</NavigationMenu.Trigger>
					<NavigationMenu.Content class="w-48 p-2">
						<NavigationMenu.Link href="/">Fleet Overview</NavigationMenu.Link>
						<NavigationMenu.Link href="/system/components">Component Catalog</NavigationMenu.Link>
					</NavigationMenu.Content>
				</NavigationMenu.Item>
				<NavigationMenu.Item>
					<NavigationMenu.Link href="/">Overview</NavigationMenu.Link>
				</NavigationMenu.Item>
			</NavigationMenu.List>
		</NavigationMenu.Root>
	</section>

	<!-- 42. pagination -->
	<section
		id="component-pagination"
		data-component="pagination"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">pagination</h3>
			<span class="font-mono text-[11px] text-muted-foreground tabular-nums">
				page {currentPage} / 4
			</span>
		</div>
		<Pagination.Root count={40} perPage={10} bind:page={currentPage}>
			{#snippet children({ pages, currentPage: active })}
				<Pagination.Content>
					<Pagination.Item>
						<Pagination.Previous />
					</Pagination.Item>
					{#each pages as p (p.key)}
						{#if p.type === 'ellipsis'}
							<Pagination.Item>
								<Pagination.Ellipsis />
							</Pagination.Item>
						{:else}
							<Pagination.Item>
								<Pagination.Link page={p} isActive={active === p.value}>
									{p.value}
								</Pagination.Link>
							</Pagination.Item>
						{/if}
					{/each}
					<Pagination.Item>
						<Pagination.Next />
					</Pagination.Item>
				</Pagination.Content>
			{/snippet}
		</Pagination.Root>
	</section>

	<!-- 43. popover -->
	<section id="component-popover" data-component="popover" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">popover</h3>
			<span class="font-mono text-[11px] text-muted-foreground">anchored panel</span>
		</div>
		<Popover.Root>
			<Popover.Trigger>
				{#snippet child({ props })}
					<Button variant="outline" size="sm" {...props}>Inspect Stale Rule</Button>
				{/snippet}
			</Popover.Trigger>
			<Popover.Content class="w-64">
				<Popover.Header>
					<Popover.Title>Stale Heartbeat Policy</Popover.Title>
					<Popover.Description>
						Nodes without a heartbeat for 30s transition to offline and instance health becomes
						unknown.
					</Popover.Description>
				</Popover.Header>
			</Popover.Content>
		</Popover.Root>
	</section>

	<!-- 44. sheet -->
	<section id="component-sheet" data-component="sheet" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">sheet</h3>
			<span class="font-mono text-[11px] text-muted-foreground">side panel</span>
		</div>
		<Sheet.Root bind:open={sheetOpen}>
			<Sheet.Trigger>
				{#snippet child({ props })}
					<Button variant="outline" size="sm" {...props}>Open Sheet</Button>
				{/snippet}
			</Sheet.Trigger>
			<Sheet.Content side="right">
				<Sheet.Header>
					<Sheet.Title>Agent Diagnostics</Sheet.Title>
					<Sheet.Description>Read-only preview panel inside the component catalog.</Sheet.Description>
				</Sheet.Header>
				<div class="px-4 text-xs text-muted-foreground">
					Runtime endpoint: unix:///run/user/1000/podman/podman.sock
				</div>
				<Sheet.Footer>
					<Sheet.Close>
						{#snippet child({ props })}
							<Button variant="outline" size="sm" {...props}>Close</Button>
						{/snippet}
					</Sheet.Close>
				</Sheet.Footer>
			</Sheet.Content>
		</Sheet.Root>
	</section>

	<!-- 45. sidebar -->
	<section id="component-sidebar" data-component="sidebar" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">sidebar</h3>
			<span class="font-mono text-[11px] text-muted-foreground">inline collapsible="none"</span>
		</div>
		<div class="h-40 overflow-hidden border border-border">
			<Sidebar.Provider class="min-h-0 h-full">
				<Sidebar.Root collapsible="none" class="w-40 border-r border-border">
					<Sidebar.Header class="border-b border-border px-2 py-1.5 text-xs font-semibold">
						Backplane
					</Sidebar.Header>
					<Sidebar.Content>
						<Sidebar.Group>
							<Sidebar.GroupLabel>Routes</Sidebar.GroupLabel>
							<Sidebar.GroupContent>
								<Sidebar.Menu>
									<Sidebar.MenuItem>
										<Sidebar.MenuButton isActive>
											<LayoutGridIcon />
											<span>Fleet</span>
										</Sidebar.MenuButton>
									</Sidebar.MenuItem>
									<Sidebar.MenuItem>
										<Sidebar.MenuButton>
											<ServerIcon />
											<span>Nodes</span>
										</Sidebar.MenuButton>
									</Sidebar.MenuItem>
								</Sidebar.Menu>
							</Sidebar.GroupContent>
						</Sidebar.Group>
					</Sidebar.Content>
				</Sidebar.Root>
				<Sidebar.Inset class="min-h-0 p-3 text-xs text-muted-foreground">
					Embedded sidebar preview container
				</Sidebar.Inset>
			</Sidebar.Provider>
		</div>
	</section>

	<!-- 46. tooltip -->
	<section id="component-tooltip" data-component="tooltip" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">tooltip</h3>
			<span class="font-mono text-[11px] text-muted-foreground">provider + trigger</span>
		</div>
		<Tooltip.Provider>
			<Tooltip.Root>
				<Tooltip.Trigger>
					{#snippet child({ props })}
						<Button variant="outline" size="sm" {...props}>Hover for tooltip</Button>
					{/snippet}
				</Tooltip.Trigger>
				<Tooltip.Content>
					<span>GET /api/v1/fleet (read-only)</span>
				</Tooltip.Content>
			</Tooltip.Root>
		</Tooltip.Provider>
	</section>
</div>
