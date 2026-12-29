<!-- Global navigation shell for the Backplane console: Fleet overview and managed instance detail. -->
<script lang="ts">
	import { page } from '$app/state';
	import LayoutGridIcon from '@lucide/svelte/icons/layout-grid';
	import ServerIcon from '@lucide/svelte/icons/server';
	import LocaleSwitcher from '$lib/components/app/locale-switcher.svelte';
	import * as Breadcrumb from '$lib/components/ui/breadcrumb/index.js';
	import * as Sidebar from '$lib/components/ui/sidebar/index.js';
	import { Separator } from '$lib/components/ui/separator/index.js';
	import { Badge } from '$lib/components/ui/badge/index.js';
	import { t } from '$lib/i18n';
	import type { Snippet } from 'svelte';

	let { children }: { children: Snippet } = $props();

	const pathname = $derived(page.url.pathname);
	const isFleetActive = $derived(pathname === '/' || pathname.startsWith('/instances'));

	const breadcrumbs = $derived.by(() => {
		if (pathname === '/') {
			return [{ label: t('shell.nav.fleet'), href: null as string | null }];
		}
		if (pathname.startsWith('/instances/')) {
			const rawId = pathname.slice('/instances/'.length);
			let decodedId = rawId;
			try {
				decodedId = decodeURIComponent(rawId);
			} catch {
				decodedId = rawId;
			}
			return [
				{ label: t('shell.nav.fleet'), href: '/' },
				{
					label: decodedId || t('shell.breadcrumb.instanceFallback'),
					href: null as string | null
				}
			];
		}
		return [{ label: t('app.name'), href: null as string | null }];
	});
</script>

<Sidebar.Provider>
	<Sidebar.Root collapsible="icon" class="border-r border-border">
		<Sidebar.Header class="border-b border-border px-2.5 py-2">
			<a
				href="/"
				class="flex items-center gap-2 text-xs font-semibold tracking-tight text-foreground outline-none focus-visible:ring-2 focus-visible:ring-ring"
			>
				<span
					class="flex size-6 shrink-0 items-center justify-center border border-border bg-primary text-primary-foreground"
				>
					<ServerIcon class="size-3.5" />
				</span>
				<div class="grid min-w-0 flex-1 leading-tight group-data-[collapsible=icon]:hidden">
					<span class="truncate text-xs font-semibold">{t('app.name')}</span>
					<span class="truncate text-[10px] font-normal text-muted-foreground">
						{t('app.subtitle')}
					</span>
				</div>
			</a>
		</Sidebar.Header>

		<Sidebar.Content>
			<Sidebar.Group>
				<Sidebar.GroupLabel class="text-[10px] font-medium uppercase tracking-wider">
					{t('shell.nav.operations')}
				</Sidebar.GroupLabel>
				<Sidebar.GroupContent>
					<Sidebar.Menu>
						<Sidebar.MenuItem>
							<Sidebar.MenuButton
								isActive={isFleetActive}
								tooltipContent={t('shell.nav.fleet')}
								class="rounded-none"
							>
								{#snippet child({ props })}
									<a href="/" {...props}>
										<LayoutGridIcon />
										<span>{t('shell.nav.fleet')}</span>
									</a>
								{/snippet}
							</Sidebar.MenuButton>
						</Sidebar.MenuItem>
					</Sidebar.Menu>
				</Sidebar.GroupContent>
			</Sidebar.Group>
		</Sidebar.Content>

		<Sidebar.Footer class="border-t border-border p-2.5 group-data-[collapsible=icon]:hidden">
			<div class="flex items-center justify-between gap-2 text-[11px] text-muted-foreground">
				<span>{t('app.phaseShort')}</span>
				<Badge variant="outline" class="h-4 rounded-none px-1.5 text-[10px]">
					{t('app.phaseMode')}
				</Badge>
			</div>
		</Sidebar.Footer>
		<Sidebar.Rail />
	</Sidebar.Root>

	<Sidebar.Inset class="min-w-0 bg-background">
		<header
			class="sticky top-0 z-20 flex h-10 shrink-0 items-center justify-between gap-2 border-b border-border bg-background px-3"
		>
			<div class="flex min-w-0 items-center gap-2">
				<Sidebar.Trigger class="-ml-1 rounded-none" aria-label={t('shell.toggleSidebar')} />
				<Separator orientation="vertical" class="h-4" />
				<Breadcrumb.Root>
					<Breadcrumb.List class="flex-nowrap text-xs">
						{#each breadcrumbs as crumb, idx (crumb.label + idx)}
							{#if idx > 0}
								<Breadcrumb.Separator />
							{/if}
							<Breadcrumb.Item class="min-w-0">
								{#if crumb.href}
									<Breadcrumb.Link href={crumb.href} class="truncate">
										{crumb.label}
									</Breadcrumb.Link>
								{:else}
									<Breadcrumb.Page class="truncate font-medium">
										{crumb.label}
									</Breadcrumb.Page>
								{/if}
							</Breadcrumb.Item>
						{/each}
					</Breadcrumb.List>
				</Breadcrumb.Root>
			</div>

			<div class="flex shrink-0 items-center gap-2">
				<LocaleSwitcher />
				<Badge
					variant="outline"
					class="hidden h-5 rounded-none px-1.5 text-[10px] text-muted-foreground sm:inline-flex"
				>
					{t('app.phaseBadge')}
				</Badge>
			</div>
		</header>

		<div class="flex min-w-0 flex-1 flex-col gap-4 p-4">
			{@render children()}
		</div>
	</Sidebar.Inset>
</Sidebar.Provider>
