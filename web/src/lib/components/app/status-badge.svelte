<script lang="ts">
	import { Badge as UiBadge } from '$lib/components/ui/badge/index.js';
	import type {
		DesktopStatus,
		HealthStatus,
		InstanceProfile,
		InstanceState,
		JobStatus,
		NodeStatus,
		SupportTier
	} from '$lib/api/generated/types.gen';
	import {
		formatDesktopStatus,
		formatHealthStatus,
		formatInstanceProfile,
		formatInstanceState,
		formatJobStatus,
		formatNodeStatus,
		formatSupportTier,
		type SemanticTone
	} from '$lib/format';
	import { t } from '$lib/i18n';
	import { cn } from '$lib/utils.js';

	type StatusProps =
		| { kind: 'node'; value: NodeStatus; class?: string; title?: string }
		| { kind: 'instance'; value: InstanceState; class?: string; title?: string }
		| { kind: 'health'; value: HealthStatus; class?: string; title?: string }
		| { kind: 'tier'; value: SupportTier; class?: string; title?: string }
		| { kind: 'job'; value: JobStatus; class?: string; title?: string }
		| { kind: 'managed'; value: boolean; class?: string; title?: string }
		| { kind: 'profile'; value: InstanceProfile | null | undefined; class?: string; title?: string }
		| {
				kind: 'desktop';
				value: DesktopStatus | null | undefined;
				profile?: InstanceProfile | null;
				compact?: boolean;
				class?: string;
				title?: string;
		  }
		| { kind: 'drift'; class?: string; title?: string };

	let props: StatusProps = $props();

	const resolved = $derived.by(
		(): {
			label: string;
			tone: SemanticTone;
			title?: string;
		} => {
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
				case 'profile':
					return {
						label: formatInstanceProfile(props.value),
						tone: props.value === 'desktop' ? 'cyan' : 'muted'
					};
				case 'desktop': {
					const formatted = formatDesktopStatus(props.value, props.profile);
					const tooltipParts = [formatted.label];
					if (formatted.display) {
						tooltipParts.push(t('runtime.desktop.display', { display: formatted.display }));
					}
					if (formatted.detail) {
						tooltipParts.push(formatted.detail);
					}
					return {
						label: props.compact ? formatted.shortLabel : formatted.label,
						tone: formatted.tone === 'ok' ? 'cyan' : formatted.tone,
						title: tooltipParts.join(' · ')
					};
				}
				case 'drift':
					return { label: t('runtime.drift.badge'), tone: 'warn' };
			}
		}
	);

	const toneClass = $derived.by(() => {
		switch (resolved.tone) {
			case 'ok':
				return 'bp-status-ok';
			case 'warn':
				return 'bp-status-warn';
			case 'error':
				return 'bp-status-error';
			case 'cyan':
				return 'bp-status-cyan';
			case 'muted':
				return 'bp-status-muted';
		}
	});
</script>

<UiBadge
	variant="outline"
	title={props.title ?? resolved.title}
	class={cn(
		'h-5 rounded-none border px-1.5 py-0 text-[11px] font-medium tabular-nums',
		toneClass,
		props.class
	)}
>
	<span>{resolved.label}</span>
</UiBadge>
