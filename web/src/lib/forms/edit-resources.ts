import { z } from 'zod';
import type { UpdateInstanceResourcesRequest } from '$lib/api/generated/types.gen';
import { formatNumber } from '$lib/format';
import { MAX_PIDS_LIMIT } from '$lib/forms/create-instance';
import { t } from '$lib/i18n';

export const GIB_BYTES = 1024 * 1024 * 1024;
const MAX_GIB = 1024; // 1 TiB ceiling
const MAX_CPUS = 256;

export const editResourcesSchema = z
	.object({
		memory_gib: z.string(),
		cpus: z.string(),
		shm_gib: z.string(),
		pids_limit: z.string()
	})
	.superRefine((data, ctx) => {
		const memRaw = data.memory_gib.trim();
		const cpusRaw = data.cpus.trim();
		const shmRaw = data.shm_gib.trim();
		const pidsRaw = data.pids_limit.trim();

		if (
			memRaw.length === 0 &&
			cpusRaw.length === 0 &&
			shmRaw.length === 0 &&
			pidsRaw.length === 0
		) {
			ctx.addIssue({
				code: 'custom',
				path: [],
				message: 'validation.resourcesAtLeastOne'
			});
			return;
		}

		if (memRaw.length > 0) {
			const parsed = Number(memRaw);
			const bytes = Math.round(parsed * GIB_BYTES);
			if (
				!Number.isFinite(parsed) ||
				parsed <= 0 ||
				parsed > MAX_GIB ||
				!Number.isSafeInteger(bytes) ||
				bytes < 1
			) {
				ctx.addIssue({
					code: 'custom',
					path: ['memory_gib'],
					message: 'validation.memoryGibRange'
				});
			}
		}

		if (cpusRaw.length > 0) {
			const parsed = Number(cpusRaw);
			if (!Number.isFinite(parsed) || parsed <= 0 || parsed > MAX_CPUS) {
				ctx.addIssue({
					code: 'custom',
					path: ['cpus'],
					message: 'validation.cpusRange'
				});
			}
		}

		if (shmRaw.length > 0) {
			const parsed = Number(shmRaw);
			const bytes = Math.round(parsed * GIB_BYTES);
			if (
				!Number.isFinite(parsed) ||
				parsed <= 0 ||
				parsed > MAX_GIB ||
				!Number.isSafeInteger(bytes) ||
				bytes < 1
			) {
				ctx.addIssue({
					code: 'custom',
					path: ['shm_gib'],
					message: 'validation.shmGibRange'
				});
			}
		}

		if (pidsRaw.length > 0) {
			const parsed = Number(pidsRaw);
			if (
				!/^\d+$/.test(pidsRaw) ||
				!Number.isInteger(parsed) ||
				parsed < 1 ||
				parsed > MAX_PIDS_LIMIT
			) {
				ctx.addIssue({
					code: 'custom',
					path: ['pids_limit'],
					message: 'validation.pidsRange'
				});
			}
		}
	});

export type EditResourcesFormData = z.infer<typeof editResourcesSchema>;

export function createDefaultEditResourcesForm(): EditResourcesFormData {
	return {
		memory_gib: '',
		cpus: '',
		shm_gib: '',
		pids_limit: ''
	};
}

/**
 * Converts validated form values into `UpdateInstanceResourcesRequest`, omitting empty fields
 * so omitted limits preserve their current stored values on the control plane.
 */
export function buildEditResourcesRequest(
	data: EditResourcesFormData
): UpdateInstanceResourcesRequest {
	const request: UpdateInstanceResourcesRequest = {};

	const memRaw = data.memory_gib.trim();
	if (memRaw.length > 0) {
		request.memory_bytes = Math.round(Number(memRaw) * GIB_BYTES);
	}

	const cpusRaw = data.cpus.trim();
	if (cpusRaw.length > 0) {
		request.cpus = Number(cpusRaw);
	}

	const shmRaw = data.shm_gib.trim();
	if (shmRaw.length > 0) {
		request.shm_bytes = Math.round(Number(shmRaw) * GIB_BYTES);
	}

	const pidsRaw = data.pids_limit.trim();
	if (pidsRaw.length > 0) {
		request.pids_limit = Number(pidsRaw);
	}

	return request;
}

export function formatEditResourcesValidationError(raw: string): string {
	switch (raw) {
		case 'validation.memoryGibRange':
			return t('validation.memoryGibRange', { max: formatNumber(MAX_GIB) });
		case 'validation.shmGibRange':
			return t('validation.shmGibRange', { max: formatNumber(MAX_GIB) });
		case 'validation.cpusRange':
			return t('validation.cpusRange');
		case 'validation.pidsRange':
			return t('validation.pidsRange', { max: formatNumber(MAX_PIDS_LIMIT) });
		case 'validation.resourcesAtLeastOne':
			return t('validation.resourcesAtLeastOne');
		default:
			return raw;
	}
}
