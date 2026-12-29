<script lang="ts">
	import { CalendarDate, type DateValue } from '@internationalized/date';
	import type { DateRange } from 'bits-ui';
	import { BarChart } from 'layerchart';
	import CheckCircle2Icon from '@lucide/svelte/icons/check-circle-2';
	import FileCodeIcon from '@lucide/svelte/icons/file-code';
	import TerminalIcon from '@lucide/svelte/icons/terminal';
	import XIcon from '@lucide/svelte/icons/x';
	import * as Attachment from '$lib/components/ui/attachment/index.js';
	import * as Bubble from '$lib/components/ui/bubble/index.js';
	import { Calendar } from '$lib/components/ui/calendar/index.js';
	import * as Carousel from '$lib/components/ui/carousel/index.js';
	import * as Chart from '$lib/components/ui/chart/index.js';
	import * as CodeBlock from '$lib/components/ui/code-block/index.js';
	import * as Marker from '$lib/components/ui/marker/index.js';
	import * as Message from '$lib/components/ui/message/index.js';
	import * as MessageScroller from '$lib/components/ui/message-scroller/index.js';
	import * as Questionnaire from '$lib/components/ui/questionnaire/index.js';
	import { RangeCalendar } from '$lib/components/ui/range-calendar/index.js';
	import * as Resizable from '$lib/components/ui/resizable/index.js';
	import { ScrollArea } from '$lib/components/ui/scroll-area/index.js';
	import * as Table from '$lib/components/ui/table/index.js';
	import * as Tabs from '$lib/components/ui/tabs/index.js';
	import * as Trace from '$lib/components/ui/trace/index.js';

	let selectedDate = $state<DateValue | undefined>(new CalendarDate(2026, 12, 29));
	let selectedRange = $state<DateRange>({
		start: new CalendarDate(2026, 12, 26),
		end: new CalendarDate(2026, 12, 29)
	});
	let activeCatalogTab = $state('nodes');
	let questionnaireSubmitted = $state(false);
	let traceOpen = $state(true);

	const chartConfig: Chart.ChartConfig = {
		instances: {
			label: 'Instances',
			color: 'var(--chart-1)'
		}
	};

	const chartData = [
		{ node: 'node-01', instances: 4 },
		{ node: 'node-02', instances: 7 },
		{ node: 'node-03', instances: 3 },
		{ node: 'node-04', instances: 5 }
	];

	const sampleSnippet = `export BACKPLANE_BIND="127.0.0.1:8080"\ncargo run -p backplane-control`;

	const sampleLogs = [
		'12:00:01Z INFO  backplane-agent heartbeat accepted node=node-01',
		'12:00:11Z INFO  backplane-agent discovered 2 hermes containers',
		'12:00:21Z INFO  backplane-control snapshot generated_at=2026-12-29T12:00:21Z',
		'12:00:31Z WARN  backplane-control node=node-02 marked offline (>30s)',
		'12:00:41Z INFO  backplane-agent heartbeat accepted node=node-01',
		'12:00:51Z INFO  backplane-agent heartbeat accepted node=node-01'
	];

	const scrollerMessages = [
		{ id: 'm1', sender: 'agent', text: 'Connected to rootless Podman socket.' },
		{ id: 'm2', sender: 'agent', text: 'Discovered container hermes-alice (running, healthy).' },
		{ id: 'm3', sender: 'control', text: 'Heartbeat 202 Accepted for node-linux-01.' },
		{ id: 'm4', sender: 'agent', text: 'Platform capabilities reported: Linux Tier 1.' }
	];
</script>

<div class="grid grid-cols-1 gap-4 lg:grid-cols-2">
	<!-- 47. calendar -->
	<section
		id="component-calendar"
		data-component="calendar"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">calendar</h3>
			<span class="font-mono text-[11px] text-muted-foreground tabular-nums">
				{selectedDate?.toString() ?? '—'}
			</span>
		</div>
		<div class="inline-block border border-border">
			<Calendar type="single" bind:value={selectedDate} />
		</div>
	</section>

	<!-- 48. range-calendar -->
	<section
		id="component-range-calendar"
		data-component="range-calendar"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">range-calendar</h3>
			<span class="font-mono text-[11px] text-muted-foreground tabular-nums">
				{selectedRange.start?.toString() ?? '—'} → {selectedRange.end?.toString() ?? '—'}
			</span>
		</div>
		<div class="inline-block border border-border">
			<RangeCalendar bind:value={selectedRange} />
		</div>
	</section>

	<!-- 49. carousel -->
	<section
		id="component-carousel"
		data-component="carousel"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">carousel</h3>
			<span class="font-mono text-[11px] text-muted-foreground">embla-carousel-svelte</span>
		</div>
		<div class="px-10">
			<Carousel.Root>
				<Carousel.Content>
					{#each ['Tier 1 · Linux', 'Tier 1 · macOS', 'Tier 2 · Windows', 'Tier 2 · FreeBSD'] as slide (slide)}
						<Carousel.Item>
							<div
								class="flex h-20 items-center justify-center border border-border bg-muted/40 text-xs font-medium"
							>
								{slide}
							</div>
						</Carousel.Item>
					{/each}
				</Carousel.Content>
				<Carousel.Previous />
				<Carousel.Next />
			</Carousel.Root>
		</div>
	</section>

	<!-- 50. chart -->
	<section id="component-chart" data-component="chart" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">chart</h3>
			<span class="font-mono text-[11px] text-muted-foreground">layerchart BarChart</span>
		</div>
		<Chart.Container config={chartConfig} class="aspect-auto h-44 w-full">
			<BarChart
				data={chartData}
				x="node"
				series={[
					{
						key: 'instances',
						label: chartConfig.instances.label,
						color: chartConfig.instances.color
					}
				]}
				axis
				grid
			>
				{#snippet tooltip()}
					<Chart.Tooltip />
				{/snippet}
			</BarChart>
		</Chart.Container>
	</section>

	<!-- 51. resizable -->
	<section
		id="component-resizable"
		data-component="resizable"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">resizable</h3>
			<span class="font-mono text-[11px] text-muted-foreground">paneforge</span>
		</div>
		<div class="h-28 border border-border">
			<Resizable.PaneGroup direction="horizontal">
				<Resizable.Pane defaultSize={45}>
					<div class="flex h-full items-center justify-center text-xs text-muted-foreground">
						Nodes Pane
					</div>
				</Resizable.Pane>
				<Resizable.Handle withHandle />
				<Resizable.Pane defaultSize={55}>
					<div class="flex h-full items-center justify-center text-xs text-muted-foreground">
						Instances Pane
					</div>
				</Resizable.Pane>
			</Resizable.PaneGroup>
		</div>
	</section>

	<!-- 52. scroll-area -->
	<section
		id="component-scroll-area"
		data-component="scroll-area"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">scroll-area</h3>
			<span class="font-mono text-[11px] text-muted-foreground">bounded log viewport</span>
		</div>
		<ScrollArea class="h-28 w-full border border-border p-2">
			<div class="space-y-1 font-mono text-[11px] text-muted-foreground">
				{#each sampleLogs as line, idx (idx)}
					<div>{line}</div>
				{/each}
			</div>
		</ScrollArea>
	</section>

	<!-- 53. table -->
	<section id="component-table" data-component="table" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">table</h3>
			<span class="font-mono text-[11px] text-muted-foreground">semantic primitives</span>
		</div>
		<Table.Root>
			<Table.Caption>Sample local Podman inventory</Table.Caption>
			<Table.Header>
				<Table.Row>
					<Table.Head>Instance</Table.Head>
					<Table.Head>State</Table.Head>
					<Table.Head class="text-right">Port</Table.Head>
				</Table.Row>
			</Table.Header>
			<Table.Body>
				<Table.Row>
					<Table.Cell class="font-mono">hermes-alice</Table.Cell>
					<Table.Cell>running</Table.Cell>
					<Table.Cell class="text-right font-mono">9120</Table.Cell>
				</Table.Row>
				<Table.Row>
					<Table.Cell class="font-mono">hermes-bob</Table.Cell>
					<Table.Cell>stopped</Table.Cell>
					<Table.Cell class="text-right font-mono">9120</Table.Cell>
				</Table.Row>
			</Table.Body>
			<Table.Footer>
				<Table.Row>
					<Table.Cell colspan={2}>Total</Table.Cell>
					<Table.Cell class="text-right font-mono">2</Table.Cell>
				</Table.Row>
			</Table.Footer>
		</Table.Root>
	</section>

	<!-- 54. tabs -->
	<section id="component-tabs" data-component="tabs" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">tabs</h3>
			<span class="font-mono text-[11px] text-muted-foreground">active: {activeCatalogTab}</span>
		</div>
		<Tabs.Root bind:value={activeCatalogTab}>
			<Tabs.List variant="line">
				<Tabs.Trigger value="nodes">Nodes</Tabs.Trigger>
				<Tabs.Trigger value="instances">Instances</Tabs.Trigger>
				<Tabs.Trigger value="platform">Platform</Tabs.Trigger>
			</Tabs.List>
			<Tabs.Content value="nodes" class="pt-2 text-xs text-muted-foreground">
				Linux and macOS Tier 1 nodes report capacity and runtime endpoints.
			</Tabs.Content>
			<Tabs.Content value="instances" class="pt-2 text-xs text-muted-foreground">
				One container equals one tenant boundary and one owner.
			</Tabs.Content>
			<Tabs.Content value="platform" class="pt-2 text-xs text-muted-foreground">
				All OS-specific logic stays isolated inside backplane-platform.
			</Tabs.Content>
		</Tabs.Root>
	</section>

	<!-- 55. attachment -->
	<section
		id="component-attachment"
		data-component="attachment"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">attachment</h3>
			<span class="font-mono text-[11px] text-muted-foreground">artifact chip</span>
		</div>
		<Attachment.Group>
			<Attachment.Root state="done" size="sm">
				<Attachment.Media>
					<FileCodeIcon />
				</Attachment.Media>
				<Attachment.Content>
					<Attachment.Title>openapi.json</Attachment.Title>
					<Attachment.Description>14.2 KiB · OpenAPI 3.1</Attachment.Description>
				</Attachment.Content>
				<Attachment.Actions>
					<Attachment.Action aria-label="Remove sample attachment">
						<XIcon class="size-3" />
					</Attachment.Action>
				</Attachment.Actions>
			</Attachment.Root>
		</Attachment.Group>
	</section>

	<!-- 56. bubble -->
	<section id="component-bubble" data-component="bubble" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">bubble</h3>
			<span class="font-mono text-[11px] text-muted-foreground">message bubbles</span>
		</div>
		<Bubble.Group class="gap-2">
			<Bubble.Root variant="muted" align="start">
				<Bubble.Content>GET /healthz → 200 OK</Bubble.Content>
			</Bubble.Root>
			<Bubble.Root variant="outline" align="end">
				<Bubble.Content>POST /api/v1/agents/heartbeat → 202 Accepted</Bubble.Content>
				<Bubble.Reactions>
					<span>ok</span>
				</Bubble.Reactions>
			</Bubble.Root>
		</Bubble.Group>
	</section>

	<!-- 57. code-block -->
	<section
		id="component-code-block"
		data-component="code-block"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">code-block</h3>
			<span class="font-mono text-[11px] text-muted-foreground">line numbers + copy</span>
		</div>
		<CodeBlock.Root size="sm">
			<CodeBlock.Header>
				<CodeBlock.Title>
					<TerminalIcon />
					<span>run-control-plane.sh</span>
				</CodeBlock.Title>
				<CodeBlock.Actions class="ms-auto">
					<CodeBlock.CopyButton value={sampleSnippet} />
				</CodeBlock.Actions>
			</CodeBlock.Header>
			<CodeBlock.Content code={sampleSnippet} lineNumbers />
			<CodeBlock.Footer>
				<span class="text-[11px]">Requires pilot auth env vars</span>
			</CodeBlock.Footer>
		</CodeBlock.Root>
	</section>

	<!-- 58. marker -->
	<section id="component-marker" data-component="marker" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">marker</h3>
			<span class="font-mono text-[11px] text-muted-foreground">timeline divider</span>
		</div>
		<div class="flex flex-col gap-3">
			<Marker.Root variant="separator">
				<Marker.Content>2026-12-29 · Phase 1 Snapshot</Marker.Content>
			</Marker.Root>
			<Marker.Root variant="border">
				<Marker.Icon>
					<CheckCircle2Icon />
				</Marker.Icon>
				<Marker.Content>OpenAPI 3.1 contract synced without drift</Marker.Content>
			</Marker.Root>
		</div>
	</section>

	<!-- 59. message -->
	<section id="component-message" data-component="message" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">message</h3>
			<span class="font-mono text-[11px] text-muted-foreground">structured transcript</span>
		</div>
		<Message.Group>
			<Message.Root align="start">
				<Message.Avatar class="size-6 text-[10px] font-medium">AG</Message.Avatar>
				<Message.Content>
					<Message.Header>backplane-agent · node-linux-01</Message.Header>
					<Bubble.Root variant="muted">
						<Bubble.Content>Reported 2 running Hermes containers.</Bubble.Content>
					</Bubble.Root>
					<Message.Footer>12:00:01 UTC</Message.Footer>
				</Message.Content>
			</Message.Root>
		</Message.Group>
	</section>

	<!-- 60. message-scroller -->
	<section
		id="component-message-scroller"
		data-component="message-scroller"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">message-scroller</h3>
			<span class="font-mono text-[11px] text-muted-foreground">@shadcn-svelte/primitives</span>
		</div>
		<div class="h-36 border border-border">
			<MessageScroller.Provider defaultScrollPosition="start">
				<MessageScroller.Root>
					<MessageScroller.Viewport class="p-2">
						<MessageScroller.Content class="gap-2">
							{#each scrollerMessages as entry (entry.id)}
								<MessageScroller.Item messageId={entry.id}>
									<div class="border border-border bg-muted/40 px-2 py-1 text-xs">
										<span class="font-mono text-[10px] text-muted-foreground">
											[{entry.sender}]
										</span>
										{entry.text}
									</div>
								</MessageScroller.Item>
							{/each}
						</MessageScroller.Content>
					</MessageScroller.Viewport>
					<MessageScroller.Button direction="end" />
				</MessageScroller.Root>
			</MessageScroller.Provider>
		</div>
	</section>

	<!-- 61. questionnaire -->
	<section
		id="component-questionnaire"
		data-component="questionnaire"
		class="border border-border bg-card p-3"
	>
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">questionnaire</h3>
			<span class="font-mono text-[11px] text-muted-foreground">
				{questionnaireSubmitted ? 'submitted locally' : '2-step preview'}
			</span>
		</div>
		<Questionnaire.Root
			defaultItem="tier"
			onSubmit={(e) => {
				e.preventDefault();
				questionnaireSubmitted = true;
			}}
		>
			<Questionnaire.Progress />
			<Questionnaire.Item name="tier" required>
				<Questionnaire.Title>Target host platform</Questionnaire.Title>
				<Questionnaire.Description>Select OS tier for node agent onboarding.</Questionnaire.Description>
				<Questionnaire.Choices>
					<Questionnaire.Choice value="linux" defaultChecked>
						<span>Linux (Tier 1)</span>
						<Questionnaire.ChoiceDescription>
							Rootless Podman + systemd user units
						</Questionnaire.ChoiceDescription>
					</Questionnaire.Choice>
					<Questionnaire.Choice value="macos">
						<span>macOS (Tier 1)</span>
						<Questionnaire.ChoiceDescription>
							Podman machine VM + launchd
						</Questionnaire.ChoiceDescription>
					</Questionnaire.Choice>
				</Questionnaire.Choices>
				<Questionnaire.Error>Select a platform tier to continue.</Questionnaire.Error>
			</Questionnaire.Item>
			<Questionnaire.Item name="note">
				<Questionnaire.Title>Operator note (optional)</Questionnaire.Title>
				<Questionnaire.Input placeholder="e.g. lab-rack-02" />
			</Questionnaire.Item>
			<Questionnaire.Actions>
				<Questionnaire.Previous>Back</Questionnaire.Previous>
				<Questionnaire.Skip>Skip</Questionnaire.Skip>
				<Questionnaire.Next>Next</Questionnaire.Next>
				<Questionnaire.Submit>Finish</Questionnaire.Submit>
			</Questionnaire.Actions>
		</Questionnaire.Root>
	</section>

	<!-- 62. trace -->
	<section id="component-trace" data-component="trace" class="border border-border bg-card p-3">
		<div class="mb-2 flex items-center justify-between border-b border-border pb-1.5">
			<h3 class="text-xs font-semibold">trace</h3>
			<span class="font-mono text-[11px] text-muted-foreground">collapsible diagnostic</span>
		</div>
		<Trace.Root>
			<Trace.Collapsible bind:open={traceOpen}>
				<Trace.CollapsibleTrigger>
					<Trace.Line status="running">
						<Trace.Icon>
							<TerminalIcon />
						</Trace.Icon>
						<Trace.Title>Inspect Podman Unix socket</Trace.Title>
						<Trace.Description>14 ms</Trace.Description>
					</Trace.Line>
				</Trace.CollapsibleTrigger>
				<Trace.CollapsibleContent class="pl-5 pt-1 text-xs text-muted-foreground">
					GET /v5.0.0/libpod/containers/json?all=true → 2 containers mapped deterministically.
				</Trace.CollapsibleContent>
			</Trace.Collapsible>
			<Trace.Line>
				<Trace.Icon>
					<CheckCircle2Icon />
				</Trace.Icon>
				<Trace.Title>POST /api/v1/agents/heartbeat</Trace.Title>
				<Trace.Description>202 Accepted</Trace.Description>
			</Trace.Line>
		</Trace.Root>
	</section>
</div>
