import { client } from '$lib/api/generated/client.gen';
import type { ApiErrorBody } from '$lib/api/generated/types.gen';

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
		message: 'Failed to load fleet data from control plane.'
	};
}
