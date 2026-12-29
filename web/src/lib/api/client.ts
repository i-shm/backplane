import { client } from '$lib/api/generated/client.gen';
import type { ApiErrorBody, JobStatus } from '$lib/api/generated/types.gen';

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
 * Extracts a safe, user-readable error summary from a generated API error response.
 */
export function formatApiError(error: unknown): FormattedApiError {
	if (isApiErrorBody(error)) {
		return {
			code: error.error.code,
			message: error.error.message,
			details: error.error.details ?? null
		};
	}
	if (error instanceof Error) {
		return {
			message: error.message || 'Unexpected network error'
		};
	}
	if (typeof error === 'string' && error.trim().length > 0) {
		return {
			message: error
		};
	}
	return {
		message: 'Request to control plane failed.'
	};
}
