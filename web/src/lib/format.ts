import type {
	InstanceAction,
	JobKind,
	OsFamily,
	PortMapping,
	RuntimeKind,
	SupportTier
} from '$lib/api/generated/types.gen';

const BYTE_UNITS = ['B', 'KiB', 'MiB', 'GiB', 'TiB'] as const;

export function formatBytes(bytes: number | null | undefined): string {
	if (bytes === null || bytes === undefined || !Number.isFinite(bytes) || bytes < 0) {
		return '—';
	}
	if (bytes === 0) return '0 B';
	let value = bytes;
	let unitIndex = 0;
	while (value >= 1024 && unitIndex < BYTE_UNITS.length - 1) {
		value /= 1024;
		unitIndex += 1;
	}
	const precision = unitIndex === 0 ? 0 : value >= 100 ? 0 : 1;
	return `${value.toFixed(precision)} ${BYTE_UNITS[unitIndex]}`;
}

export function formatTimestamp(iso: string | null | undefined): string {
	if (!iso) return '—';
	const date = new Date(iso);
	if (Number.isNaN(date.getTime())) return iso;
	return date.toISOString().replace('T', ' ').slice(0, 19) + ' UTC';
}

export function formatRelativeTime(iso: string | null | undefined, nowMs = Date.now()): string {
	if (!iso) return '—';
	const date = new Date(iso);
	if (Number.isNaN(date.getTime())) return iso;
	const diffSeconds = Math.round((nowMs - date.getTime()) / 1000);
	if (diffSeconds < 0) return 'just now';
	if (diffSeconds < 5) return 'just now';
	if (diffSeconds < 60) return `${diffSeconds}s ago`;
	const diffMinutes = Math.floor(diffSeconds / 60);
	if (diffMinutes < 60) return `${diffMinutes}m ago`;
	const diffHours = Math.floor(diffMinutes / 60);
	if (diffHours < 24) return `${diffHours}h ago`;
	const diffDays = Math.floor(diffHours / 24);
	return `${diffDays}d ago`;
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
			return 'Unknown';
		default:
			return '—';
	}
}

export function formatSupportTier(tier: SupportTier | null | undefined): string {
	switch (tier) {
		case 'tier1':
			return 'Tier 1';
		case 'tier2':
			return 'Tier 2';
		case 'unsupported':
			return 'Unsupported';
		default:
			return '—';
	}
}

export function formatRuntimeKind(kind: RuntimeKind | null | undefined): string {
	switch (kind) {
		case 'podman_rootless':
			return 'Podman (rootless)';
		case 'podman_machine':
			return 'Podman machine';
		case 'podman_wsl2':
			return 'Podman (WSL2)';
		case 'podman_remote':
			return 'Podman remote';
		default:
			return '—';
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
			return 'Create instance';
		case 'start_instance':
			return 'Start instance';
		case 'stop_instance':
			return 'Stop instance';
		case 'restart_instance':
			return 'Restart instance';
		case 'delete_instance':
			return 'Delete instance';
		default:
			return 'Lifecycle job';
	}
}

export function formatInstanceAction(action: InstanceAction): string {
	switch (action) {
		case 'start':
			return 'Start';
		case 'stop':
			return 'Stop';
		case 'restart':
			return 'Restart';
		case 'delete':
			return 'Delete';
	}
}
