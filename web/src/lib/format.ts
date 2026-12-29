import type {
	HealthStatus,
	InstanceAction,
	InstanceState,
	JobKind,
	JobStatus,
	NodeStatus,
	OsFamily,
	PortMapping,
	RemoveMode,
	RuntimeKind,
	SupportTier
} from '$lib/api/generated/types.gen';
import { getLocale, t, type Locale } from '$lib/i18n';

const BYTE_UNITS = ['B', 'KiB', 'MiB', 'GiB', 'TiB'] as const;

export function formatNumber(
	value: number,
	options?: Intl.NumberFormatOptions,
	activeLocale?: Locale
): string {
	const loc = activeLocale ?? getLocale();
	try {
		return new Intl.NumberFormat(loc, options).format(value);
	} catch {
		return String(value);
	}
}

export function formatBytes(
	bytes: number | null | undefined,
	activeLocale?: Locale
): string {
	if (bytes === null || bytes === undefined || !Number.isFinite(bytes) || bytes < 0) {
		return '—';
	}
	const loc = activeLocale ?? getLocale();
	if (bytes === 0) return `0 ${BYTE_UNITS[0]}`;
	let value = bytes;
	let unitIndex = 0;
	while (value >= 1024 && unitIndex < BYTE_UNITS.length - 1) {
		value /= 1024;
		unitIndex += 1;
	}
	const precision = unitIndex === 0 ? 0 : value >= 100 ? 0 : 1;
	const formatted = formatNumber(
		value,
		{
			minimumFractionDigits: precision,
			maximumFractionDigits: precision
		},
		loc
	);
	return `${formatted} ${BYTE_UNITS[unitIndex]}`;
}

export function formatTimestamp(
	iso: string | null | undefined,
	activeLocale?: Locale
): string {
	if (!iso) return '—';
	const date = new Date(iso);
	if (Number.isNaN(date.getTime())) return iso;
	const loc = activeLocale ?? getLocale();
	try {
		return new Intl.DateTimeFormat(loc, {
			year: 'numeric',
			month: '2-digit',
			day: '2-digit',
			hour: '2-digit',
			minute: '2-digit',
			second: '2-digit',
			hour12: false
		}).format(date);
	} catch {
		return date.toISOString().replace('T', ' ').slice(0, 19) + ' UTC';
	}
}

export function formatRelativeTime(
	iso: string | null | undefined,
	nowMs = Date.now(),
	activeLocale?: Locale
): string {
	if (!iso) return '—';
	const date = new Date(iso);
	if (Number.isNaN(date.getTime())) return iso;
	const loc = activeLocale ?? getLocale();
	const diffSeconds = Math.round((nowMs - date.getTime()) / 1000);
	if (diffSeconds < 5) return t('time.justNow');

	try {
		const rtf = new Intl.RelativeTimeFormat(loc, {
			numeric: 'auto',
			style: 'narrow'
		});
		if (diffSeconds < 60) {
			return rtf.format(-diffSeconds, 'second');
		}
		const diffMinutes = Math.floor(diffSeconds / 60);
		if (diffMinutes < 60) {
			return rtf.format(-diffMinutes, 'minute');
		}
		const diffHours = Math.floor(diffMinutes / 60);
		if (diffHours < 24) {
			return rtf.format(-diffHours, 'hour');
		}
		const diffDays = Math.floor(diffHours / 24);
		return rtf.format(-diffDays, 'day');
	} catch {
		if (diffSeconds < 60) return t('time.secondsAgo', { count: diffSeconds });
		const diffMinutes = Math.floor(diffSeconds / 60);
		if (diffMinutes < 60) return t('time.minutesAgo', { count: diffMinutes });
		const diffHours = Math.floor(diffMinutes / 60);
		if (diffHours < 24) return t('time.hoursAgo', { count: diffHours });
		const diffDays = Math.floor(diffHours / 24);
		return t('time.daysAgo', { count: diffDays });
	}
}

export function formatOsFamily(os: OsFamily | null | undefined): string {
	switch (os) {
		case 'linux':
			return 'Linux';
		case 'macos':
			return 'macOS';
		case 'windows':
			return 'Windows';
		case 'freebsd':
			return 'FreeBSD';
		case 'unknown':
			return t('platform.os.unknown');
		default:
			return '—';
	}
}

export function formatSupportTier(tier: SupportTier | null | undefined): string {
	switch (tier) {
		case 'tier1':
			return t('status.tier.tier1');
		case 'tier2':
			return t('status.tier.tier2');
		case 'unsupported':
			return t('status.tier.unsupported');
		default:
			return '—';
	}
}

export function formatRuntimeKind(kind: RuntimeKind | null | undefined): string {
	switch (kind) {
		case 'podman_rootless':
			return t('platform.runtime.podmanRootless');
		case 'podman_machine':
			return t('platform.runtime.podmanMachine');
		case 'podman_wsl2':
			return t('platform.runtime.podmanWsl2');
		case 'podman_remote':
			return t('platform.runtime.podmanRemote');
		default:
			return '—';
	}
}

export function formatNodeStatus(status: NodeStatus): string {
	switch (status) {
		case 'online':
			return t('status.node.online');
		case 'degraded':
			return t('status.node.degraded');
		case 'offline':
			return t('status.node.offline');
	}
}

export function formatInstanceState(state: InstanceState): string {
	switch (state) {
		case 'running':
			return t('status.instance.running');
		case 'pending':
			return t('status.instance.pending');
		case 'provisioning':
			return t('status.instance.provisioning');
		case 'degraded':
			return t('status.instance.degraded');
		case 'stopped':
			return t('status.instance.stopped');
		case 'failed':
			return t('status.instance.failed');
		case 'deleting':
			return t('status.instance.deleting');
	}
}

export function formatHealthStatus(health: HealthStatus): string {
	switch (health) {
		case 'healthy':
			return t('status.health.healthy');
		case 'unhealthy':
			return t('status.health.unhealthy');
		case 'unknown':
			return t('status.health.unknown');
	}
}

export function formatJobStatus(status: JobStatus): string {
	switch (status) {
		case 'pending':
			return t('status.job.pending');
		case 'running':
			return t('status.job.running');
		case 'succeeded':
			return t('status.job.succeeded');
		case 'failed':
			return t('status.job.failed');
	}
}

export function formatDesiredState(desiredState: string | null | undefined): string {
	if (!desiredState) return '—';
	switch (desiredState) {
		case 'running':
		case 'pending':
		case 'provisioning':
		case 'degraded':
		case 'stopped':
		case 'failed':
		case 'deleting':
			return formatInstanceState(desiredState);
		default:
			return desiredState;
	}
}

export function formatPortMapping(port: PortMapping): string {
	const hostPart =
		port.host_port != null
			? `${port.host_ip ? `${port.host_ip}:` : ''}${port.host_port}->`
			: '';
	return `${hostPart}${port.container_port}/${port.protocol}`;
}

export function formatJobKind(kind: JobKind | null | undefined): string {
	switch (kind) {
		case 'create_instance':
			return t('job.kind.create');
		case 'start_instance':
			return t('job.kind.start');
		case 'stop_instance':
			return t('job.kind.stop');
		case 'restart_instance':
			return t('job.kind.restart');
		case 'delete_instance':
			return t('job.kind.delete');
		case 'archive_instance':
			return t('job.kind.archive');
		case 'export_instance':
			return t('job.kind.export');
		default:
			return t('job.kind.generic');
	}
}

export function formatRemoveMode(mode: RemoveMode): string {
	switch (mode) {
		case 'delete':
			return t('removeMode.delete');
		case 'archive':
			return t('removeMode.archive');
		case 'export':
			return t('removeMode.export');
	}
}

export function formatInstanceAction(action: InstanceAction): string {
	switch (action) {
		case 'start':
			return t('actions.start');
		case 'stop':
			return t('actions.stop');
		case 'restart':
			return t('actions.restart');
		case 'delete':
			return t('actions.delete');
	}
}

export interface ImageReferenceParts {
	repository: string;
	shortName: string;
	tag: string | null;
}

/**
 * Splits a container image reference into repository, short name, and version tag/digest
 * while preserving registry host ports (for example `localhost:5000/app:v1`).
 */
export function splitImageReference(image: string): ImageReferenceParts {
	const trimmed = image.trim();
	const atIdx = trimmed.indexOf('@');
	if (atIdx > 0) {
		const repository = trimmed.slice(0, atIdx);
		const lastSlash = repository.lastIndexOf('/');
		return {
			repository,
			shortName: lastSlash >= 0 ? repository.slice(lastSlash + 1) : repository,
			tag: trimmed.slice(atIdx)
		};
	}

	const lastSlash = trimmed.lastIndexOf('/');
	const lastColon = trimmed.lastIndexOf(':');
	if (lastColon > lastSlash) {
		const repository = trimmed.slice(0, lastColon);
		return {
			repository,
			shortName: lastSlash >= 0 ? repository.slice(lastSlash + 1) : repository,
			tag: trimmed.slice(lastColon + 1)
		};
	}

	return {
		repository: trimmed,
		shortName: lastSlash >= 0 ? trimmed.slice(lastSlash + 1) : trimmed,
		tag: null
	};
}
