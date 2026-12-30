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
	import StatusLed from '$lib/components/app/status-led.svelte';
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
			led?: boolean;
			pulse?: boolean;
			title?: string;
		} => {
			switch (props.kind) {
				case 'node':
					switch (props.value) {
						case 'online':
							return { label: formatNodeStatus(props.value), tone: 'ok', led: true, pulse: true };
						case 'degraded':
							return { label: formatNodeStatus(props.value), tone: 'warn', led: true, pulse: true };
						case 'offline':
							return { label: formatNodeStatus(props.value), tone: 'error', led: true };
					}
				case 'instance':
					switch (props.value) {
						case 'running':
							return {
								label: formatInstanceState(props.value),
								tone: 'ok',
								led: true,
								pulse: true
							};
						case 'pending':
							return { label: formatInstanceState(props.value), tone: 'muted', led: true };
						case 'provisioning':
							return {
								label: formatInstanceState(props.value),
								tone: 'warn',
								led: true,
								pulse: true
							};
						case 'degraded':
							return {
								label: formatInstanceState(props.value),
								tone: 'warn',
								led: true,
								pulse: true
							};
						case 'stopped':
							return { label: formatInstanceState(props.value), tone: 'muted', led: true };
						case 'failed':
							return { label: formatInstanceState(props.value), tone: 'error', led: true };
						case 'deleting':
							return {
								label: formatInstanceState(props.value),
								tone: 'warn',
								led: true,
								pulse: true
							};
					}
				case 'health':
					switch (props.value) {
						case 'healthy':
							return { label: formatHealthStatus(props.value), tone: 'ok', led: true };
						case 'unhealthy':
							return { label: formatHealthStatus(props.value), tone: 'error', led: true };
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
							return { label: formatJobStatus(props.value), tone: 'muted', led: true, pulse: true };
						case 'running':
							return { label: formatJobStatus(props.value), tone: 'warn', led: true, pulse: true };
						case 'succeeded':
							return { label: formatJobStatus(props.value), tone: 'ok', led: true };
						case 'failed':
							return { label: formatJobStatus(props.value), tone: 'error', led: true };
					}
				case 'managed':
					return props.value
						? { label: t('status.ownership.managed'), tone: 'ok' }
						: { label: t('status.ownership.discovered'), tone: 'muted' };
				case 'profile':
					return {
						label: t('bus.profileTag', {
							profile: formatInstanceProfile(props.value).toUpperCase()
						}),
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
						led: formatted.tone === 'ok' || formatted.tone === 'warn',
						pulse: formatted.tone === 'ok',
						title: tooltipParts.join(' · ')
					};
				}
				case 'drift':
					return { label: t('runtime.drift.badge'), tone: 'warn', led: true };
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
		'h-5 gap-1.5 rounded-none border px-1.5 py-0 font-mono text-[10px] font-medium uppercase tracking-[0.04em] tabular-nums',
		toneClass,
		props.class
	)}
>
	{#if resolved.led}
		<StatusLed tone={resolved.tone} pulse={Boolean(resolved.pulse)} size="xs" />
	{/if}
	<span>{resolved.label}</span>
</UiBadge>
