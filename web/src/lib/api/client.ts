import { client } from '$lib/api/generated/client.gen';
import type { ApiErrorBody, JobStatus } from '$lib/api/generated/types.gen';
import { t, type MessageKey } from '$lib/i18n';

let configured = false;

/**
 * Configures the generated Hey API client once for same-origin relative requests.
 * Generated SDK operations already carry `/api/v1/...` or `/healthz` paths, so
 * `baseUrl` stays empty to avoid double-prefixing.
 */
export function configureApiClient(): void {
	if (configured) return;
	client.setConfig({
		baseUrl: '',
		credentials: 'same-origin'
	});
	configured = true;
}

/**
 * Generates an ASCII non-control `Idempotency-Key` header value (max 128 chars)
 * for safe mutation retries against control-plane endpoints.
 */
export function createIdempotencyKey(prefix: string): string {
	const suffix =
		typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function'
			? crypto.randomUUID()
			: `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
	return `${prefix}-${suffix}`.slice(0, 128);
}

/**
 * Returns `true` when a lifecycle job has reached a terminal state (`succeeded` or `failed`).
 */
export function isTerminalJobStatus(status: JobStatus | null | undefined): boolean {
	return status === 'succeeded' || status === 'failed';
}

export interface FormattedApiError {
	code?: string;
	message: string;
	details?: string | null;
}

const API_ERROR_CODE_MAP: Record<string, MessageKey> = {
	unauthorized: 'errors.api.unauthorized',
	not_found: 'errors.api.notFound',
	invalid_json: 'errors.api.invalidJson',
	invalid_instance_spec: 'errors.api.invalidInstanceSpec',
	invalid_idempotency_key: 'errors.api.invalidIdempotencyKey',
	invalid_request: 'errors.api.invalidRequest',
	node_name_conflict: 'errors.api.nodeNameConflict',
	instance_already_exists: 'errors.api.instanceAlreadyExists',
	instance_unmanaged: 'errors.api.instanceUnmanaged',
	idempotency_conflict: 'errors.api.idempotencyConflict',
	job_in_progress: 'errors.api.jobInProgress',
	job_node_mismatch: 'errors.api.jobNodeMismatch',
	job_not_running: 'errors.api.jobNotRunning',
	internal_error: 'errors.api.internalError'
};

function isApiErrorBody(value: unknown): value is ApiErrorBody {
	if (typeof value !== 'object' || value === null || !('error' in value)) {
		return false;
	}
	const err = (value as { error?: unknown }).error;
	return (
		typeof err === 'object' &&
		err !== null &&
		'code' in err &&
		typeof (err as { code?: unknown }).code === 'string' &&
		'message' in err &&
		typeof (err as { message?: unknown }).message === 'string'
	);
}

/**
 * Extracts a localized, user-readable error summary from a generated API error response,
 * keeping raw server details on a secondary line only when informative.
 */
export function formatApiError(error: unknown): FormattedApiError {
	if (isApiErrorBody(error)) {
		const code = error.error.code;
		const mappedKey = API_ERROR_CODE_MAP[code];
		const rawMessage = error.error.message.trim();
		const rawDetails = error.error.details?.trim() ?? '';

		if (mappedKey) {
			const localized = t(mappedKey);
			const secondaryParts: string[] = [];
			if (rawMessage && rawMessage !== localized) {
				secondaryParts.push(rawMessage);
			}
			if (rawDetails && rawDetails !== rawMessage && rawDetails !== localized) {
				secondaryParts.push(rawDetails);
			}
			return {
				code,
				message: localized,
				details: secondaryParts.length > 0 ? secondaryParts.join(' · ') : null
			};
		}

		const fallbackParts: string[] = [];
		if (rawMessage) fallbackParts.push(rawMessage);
		if (rawDetails && rawDetails !== rawMessage) fallbackParts.push(rawDetails);
		return {
			code,
			message: t('errors.api.unknown'),
			details: fallbackParts.length > 0 ? fallbackParts.join(' · ') : null
		};
	}

	if (error instanceof Error) {
		const raw = error.message.trim();
		return {
			message: t('errors.api.network'),
			details: raw.length > 0 ? raw : null
		};
	}

	if (typeof error === 'string' && error.trim().length > 0) {
		return {
			message: t('errors.api.requestFailed'),
			details: error.trim()
		};
	}

	return {
		message: t('errors.api.requestFailed')
	};
}
