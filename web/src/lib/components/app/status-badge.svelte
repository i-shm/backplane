<script lang="ts">
	import { Badge as UiBadge } from '$lib/components/ui/badge/index.js';
	import type {
		HealthStatus,
		InstanceState,
		JobStatus,
		NodeStatus,
		SupportTier
	} from '$lib/api/generated/types.gen';
	import { cn } from '$lib/utils.js';

	type StatusProps =
		| { kind: 'node'; value: NodeStatus; class?: string }
		| { kind: 'instance'; value: InstanceState; class?: string }
		| { kind: 'health'; value: HealthStatus; class?: string }
		| { kind: 'tier'; value: SupportTier; class?: string }
		| { kind: 'job'; value: JobStatus; class?: string }
		| { kind: 'managed'; value: boolean; class?: string };

	let props: StatusProps = $props();

	type Tone = 'ok' | 'warn' | 'error' | 'muted';

	const resolved = $derived.by((): { label: string; tone: Tone } => {
		switch (props.kind) {
			case 'node':
				switch (props.value) {
					case 'online':
						return { label: 'online', tone: 'ok' };
					case 'degraded':
						return { label: 'degraded', tone: 'warn' };
					case 'offline':
						return { label: 'offline', tone: 'error' };
				}
			case 'instance':
				switch (props.value) {
					case 'running':
						return { label: 'running', tone: 'ok' };
					case 'pending':
						return { label: 'pending', tone: 'muted' };
					case 'provisioning':
						return { label: 'provisioning', tone: 'warn' };
					case 'degraded':
						return { label: 'degraded', tone: 'warn' };
					case 'stopped':
						return { label: 'stopped', tone: 'muted' };
					case 'failed':
						return { label: 'failed', tone: 'error' };
					case 'deleting':
						return { label: 'deleting', tone: 'warn' };
				}
			case 'health':
				switch (props.value) {
					case 'healthy':
						return { label: 'healthy', tone: 'ok' };
					case 'unhealthy':
						return { label: 'unhealthy', tone: 'error' };
					case 'unknown':
						return { label: 'unknown', tone: 'muted' };
				}
			case 'tier':
				switch (props.value) {
					case 'tier1':
						return { label: 'Tier 1', tone: 'ok' };
					case 'tier2':
						return { label: 'Tier 2', tone: 'warn' };
					case 'unsupported':
						return { label: 'Unsupported', tone: 'error' };
				}
			case 'job':
				switch (props.value) {
					case 'pending':
						return { label: 'pending', tone: 'muted' };
					case 'running':
						return { label: 'running', tone: 'warn' };
					case 'succeeded':
						return { label: 'succeeded', tone: 'ok' };
					case 'failed':
						return { label: 'failed', tone: 'error' };
				}
			case 'managed':
				return props.value
					? { label: 'managed', tone: 'ok' }
					: { label: 'unmanaged', tone: 'muted' };
		}
	});

	const toneClass = $derived.by(() => {
		switch (resolved.tone) {
			case 'ok':
				return 'bp-status-ok';
			case 'warn':
				return 'bp-status-warn';
			case 'error':
				return 'bp-status-error';
			case 'muted':
				return 'bp-status-muted';
		}
	});
</script>

<UiBadge
	variant="outline"
	class={cn(
		'h-5 rounded-none border px-1.5 py-0 text-[11px] font-medium tracking-normal tabular-nums',
		toneClass,
		props.class
	)}
>
	{resolved.label}
</UiBadge>
