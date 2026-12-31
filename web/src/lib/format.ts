import type {
	DesktopStatus,
	HealthStatus,
	InstanceAction,
	InstanceProfile,
	InstanceState,
	InstanceSummary,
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
		case 'update_instance':
			return t('job.kind.update');
		case 'update_resources':
			return t('job.kind.updateResources');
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

export function formatInstanceProfile(profile: InstanceProfile | null | undefined): string {
	switch (profile) {
		case 'headless':
			return t('status.profile.headless');
		case 'desktop':
			return t('status.profile.desktop');
		default:
			return t('status.profile.unknown');
	}
}

/**
 * Formats an OCI image digest (e.g. `sha256:0123456789abcdef...`) into a compact short form
 * (`sha256:0123456789ab`) while returning `null` when absent.
 */
export function formatShortDigest(digest: string | null | undefined): string | null {
	const trimmed = digest?.trim();
	if (!trimmed) return null;
	const colonIdx = trimmed.indexOf(':');
	if (colonIdx > 0) {
		const algo = trimmed.slice(0, colonIdx);
		const hex = trimmed.slice(colonIdx + 1);
		if (hex.length <= 12) return trimmed;
		return `${algo}:${hex.slice(0, 12)}`;
	}
	if (trimmed.length <= 12) return trimmed;
	return trimmed.slice(0, 12);
}

export type SemanticTone = 'ok' | 'warn' | 'error' | 'muted' | 'cyan';

/**
 * Formats a zero-indexed node position as a 2-digit hardware slot label (e.g. `01`, `02`).
 */
export function formatNodeSlotNumber(index: number): string {
	return String(index + 1).padStart(2, '0');
}

/**
 * Returns the primary exposed port number for technical bus tagging (`PORT 19122`),
 * preferring a published host port and falling back to the container port.
 */
export function extractPrimaryPort(ports: ReadonlyArray<PortMapping> | null | undefined): number | null {
	if (!ports || ports.length === 0) return null;
	const published = ports.find((p) => p.host_port != null);
	if (published && published.host_port != null) {
		return published.host_port;
	}
	return ports[0]?.container_port ?? null;
}

/**
 * Returns `true` when an instance warrants operator attention (failed/degraded state,
 * unhealthy check, offline hosting node, or detected Hermes version drift).
 */
export function isInstanceAttention(
	instance: InstanceSummary,
	hostNodeStatus?: NodeStatus | null,
	drift?: VersionDriftInfo | null
): boolean {
	if (instance.state === 'failed' || instance.state === 'degraded') return true;
	if (instance.health === 'unhealthy') return true;
	if (hostNodeStatus === 'offline') return true;
	if (drift != null) return true;
	return false;
}

export interface FormattedDesktopStatus {
	label: string;
	shortLabel: string;
	tone: SemanticTone;
	display: string | null;
	detail: string | null;
}

export function formatDesktopStatus(
	status: DesktopStatus | null | undefined,
	profile?: InstanceProfile | null
): FormattedDesktopStatus {
	if (!status) {
		if (profile === 'desktop') {
			return {
				label: t('runtime.desktop.unknown'),
				shortLabel: t('runtime.desktop.shortUnknown'),
				tone: 'muted',
				display: null,
				detail: null
			};
		}
		return {
			label: t('runtime.desktop.notApplicable'),
			shortLabel: t('status.profile.headless'),
			tone: 'muted',
			display: null,
			detail: null
		};
	}

	const display = status.display?.trim() || null;
	const detail = status.detail?.trim() || null;

	if (status.available && status.computer_use_ready) {
		return {
			label: t('runtime.desktop.ready'),
			shortLabel: t('runtime.desktop.shortReady'),
			tone: 'ok',
			display,
			detail
		};
	}

	if (status.available) {
		return {
			label: t('runtime.desktop.availableNotReady'),
			shortLabel: t('runtime.desktop.shortNotReady'),
			tone: 'warn',
			display,
			detail
		};
	}

	return {
		label: t('runtime.desktop.unavailable'),
		shortLabel: t('runtime.desktop.shortUnavailable'),
		tone: profile === 'desktop' ? 'warn' : 'muted',
		display,
		detail
	};
}

interface ParsedSemverCore {
	major: number;
	minor: number;
	patch: number;
	raw: string;
}

function parseSemverCore(raw: string | null | undefined): ParsedSemverCore | null {
	const trimmed = raw?.trim();
	if (!trimmed) return null;
	const match = /^v?(\d+)\.(\d+)(?:\.(\d+))?(?:[-+].*)?$/i.exec(trimmed);
	if (!match) return null;
	const major = Number(match[1]);
	const minor = Number(match[2]);
	const patch = match[3] !== undefined ? Number(match[3]) : 0;
	if (!Number.isInteger(major) || !Number.isInteger(minor) || !Number.isInteger(patch)) {
		return null;
	}
	return { major, minor, patch, raw: trimmed };
}

function compareSemverCore(a: ParsedSemverCore, b: ParsedSemverCore): number {
	if (a.major !== b.major) return a.major - b.major;
	if (a.minor !== b.minor) return a.minor - b.minor;
	return a.patch - b.patch;
}

function normalizeVersionToken(raw: string): string {
	return raw.trim().replace(/^v/i, '').toLowerCase();
}

export type VersionDriftInfo =
	| { kind: 'tag_mismatch'; actualVersion: string; expectedVersion: string }
	| { kind: 'behind_fleet'; actualVersion: string; latestVersion: string }
	| { kind: 'fleet_mismatch'; actualVersion: string };

/**
 * Detects version drift for a single instance from its reported Hermes version, image tag,
 * and the rest of the fleet's reported Hermes versions.
 */
export function detectVersionDrift(
	instance: InstanceSummary,
	fleetInstances: ReadonlyArray<InstanceSummary> = []
): VersionDriftInfo | null {
	const actualVersion = instance.version?.trim() ?? '';
	if (!actualVersion) return null;

	const actualSemver = parseSemverCore(actualVersion);
	const imageTag = splitImageReference(instance.image).tag;

	// 1. Check whether the reported runtime version disagrees with a semver image tag.
	if (imageTag && !imageTag.startsWith('@') && actualSemver) {
		const tagSemver = parseSemverCore(imageTag);
		if (tagSemver && compareSemverCore(actualSemver, tagSemver) !== 0) {
			return {
				kind: 'tag_mismatch',
				actualVersion,
				expectedVersion: imageTag
			};
		}
	}

	// 2. Compare against reported versions across the fleet.
	let latestSemver: ParsedSemverCore | null = null;
	const distinctNormalized = new Set<string>();

	for (const candidate of fleetInstances) {
		const candidateVersion = candidate.version?.trim();
		if (!candidateVersion) continue;
		distinctNormalized.add(normalizeVersionToken(candidateVersion));
		const parsed = parseSemverCore(candidateVersion);
		if (parsed && (!latestSemver || compareSemverCore(parsed, latestSemver) > 0)) {
			latestSemver = parsed;
		}
	}

	if (actualSemver && latestSemver && compareSemverCore(actualSemver, latestSemver) < 0) {
		return {
			kind: 'behind_fleet',
			actualVersion,
			latestVersion: latestSemver.raw
		};
	}

	if (!actualSemver && distinctNormalized.size > 1) {
		return {
			kind: 'fleet_mismatch',
			actualVersion
		};
	}

	return null;
}

export function formatVersionDriftReason(drift: VersionDriftInfo): string {
	switch (drift.kind) {
		case 'tag_mismatch':
			return t('runtime.drift.tagMismatch', {
				actual: drift.actualVersion,
				expected: drift.expectedVersion
			});
		case 'behind_fleet':
			return t('runtime.drift.behindFleet', {
				actual: drift.actualVersion,
				latest: drift.latestVersion
			});
		case 'fleet_mismatch':
			return t('runtime.drift.fleetMismatch', {
				actual: drift.actualVersion
			});
	}
}

export interface FleetVersionDriftSummary {
	driftedCount: number;
	latestVersion: string | null;
}

export function summarizeFleetVersionDrift(
	fleetInstances: ReadonlyArray<InstanceSummary>
): FleetVersionDriftSummary {
	let driftedCount = 0;
	let latestSemver: ParsedSemverCore | null = null;

	for (const item of fleetInstances) {
		const parsed = parseSemverCore(item.version);
		if (parsed && (!latestSemver || compareSemverCore(parsed, latestSemver) > 0)) {
			latestSemver = parsed;
		}
		if (detectVersionDrift(item, fleetInstances) !== null) {
			driftedCount += 1;
		}
	}

	return {
		driftedCount,
		latestVersion: latestSemver?.raw ?? null
	};
}

/**
 * Clamps a numeric percentage value to the `[0, 100]` range, returning `0` for non-finite inputs.
 */
export function clampPercent(value: number): number {
	if (!Number.isFinite(value)) return 0;
	return Math.min(100, Math.max(0, value));
}

/**
 * Formats a `0..100` percentage value for display (e.g. `42.5%`), returning `—` when missing.
 */
export function formatPercent(
	value: number | null | undefined,
	options?: { maximumFractionDigits?: number; minimumFractionDigits?: number },
	activeLocale?: Locale
): string {
	if (value === null || value === undefined || !Number.isFinite(value)) {
		return '—';
	}
	const clamped = clampPercent(value);
	const formatted = formatNumber(
		clamped,
		{
			minimumFractionDigits: options?.minimumFractionDigits ?? 0,
			maximumFractionDigits: options?.maximumFractionDigits ?? 1
		},
		activeLocale
	);
	return `${formatted}%`;
}

/**
 * Computes a clamped `0..100` utilization percentage from `used / total`, returning `null`
 * when either operand is missing, non-finite, negative, or `total <= 0`.
 */
export function ratioPercent(
	used: number | null | undefined,
	total: number | null | undefined
): number | null {
	if (
		used === null ||
		used === undefined ||
		total === null ||
		total === undefined ||
		!Number.isFinite(used) ||
		!Number.isFinite(total) ||
		total <= 0 ||
		used < 0
	) {
		return null;
	}
	return clampPercent((used / total) * 100);
}
