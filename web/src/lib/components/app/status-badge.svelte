<script lang="ts">
	import { Badge as UiBadge } from '$lib/components/ui/badge/index.js';
	import type {
		HealthStatus,
		InstanceState,
		JobStatus,
		NodeStatus,
		SupportTier
	} from '$lib/api/generated/types.gen';
	import {
		formatHealthStatus,
		formatInstanceState,
		formatJobStatus,
		formatNodeStatus,
		formatSupportTier
	} from '$lib/format';
	import { t } from '$lib/i18n';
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
						return { label: formatNodeStatus(props.value), tone: 'ok' };
					case 'degraded':
						return { label: formatNodeStatus(props.value), tone: 'warn' };
					case 'offline':
						return { label: formatNodeStatus(props.value), tone: 'error' };
				}
			case 'instance':
				switch (props.value) {
					case 'running':
						return { label: formatInstanceState(props.value), tone: 'ok' };
					case 'pending':
						return { label: formatInstanceState(props.value), tone: 'muted' };
					case 'provisioning':
						return { label: formatInstanceState(props.value), tone: 'warn' };
					case 'degraded':
						return { label: formatInstanceState(props.value), tone: 'warn' };
					case 'stopped':
						return { label: formatInstanceState(props.value), tone: 'muted' };
					case 'failed':
						return { label: formatInstanceState(props.value), tone: 'error' };
					case 'deleting':
						return { label: formatInstanceState(props.value), tone: 'warn' };
				}
			case 'health':
				switch (props.value) {
					case 'healthy':
						return { label: formatHealthStatus(props.value), tone: 'ok' };
					case 'unhealthy':
						return { label: formatHealthStatus(props.value), tone: 'error' };
					case 'unknown':
						return { label: formatHealthStatus(props.value), tone: 'muted' };
				}
			case 'tier':
				switch (props.value) {
					case 'tier1':
						return { label: formatSupportTier(props.value), tone: 'ok' };
					case 'tier2':
						return { label: formatSupportTier(props.value), tone: 'warn' };
					case 'unsupported':
						return { label: formatSupportTier(props.value), tone: 'error' };
				}
			case 'job':
				switch (props.value) {
					case 'pending':
						return { label: formatJobStatus(props.value), tone: 'muted' };
					case 'running':
						return { label: formatJobStatus(props.value), tone: 'warn' };
					case 'succeeded':
						return { label: formatJobStatus(props.value), tone: 'ok' };
					case 'failed':
						return { label: formatJobStatus(props.value), tone: 'error' };
				}
			case 'managed':
				return props.value
					? { label: t('status.ownership.managed'), tone: 'ok' }
					: { label: t('status.ownership.discovered'), tone: 'muted' };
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
