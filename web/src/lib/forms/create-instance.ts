import { z } from 'zod';
import type { CreateInstanceRequest } from '$lib/api/generated/types.gen';
import { formatNumber } from '$lib/format';
import { t, type MessageKey } from '$lib/i18n';

export const DEFAULT_HERMES_IMAGE = 'docker.io/nousresearch/hermes-agent:v1.1.2-desktop';
export const DEFAULT_HOST_PORT = '19122';
export const MAX_IMAGE_REF_LEN = 512;
export const MAX_PIDS_LIMIT = 1_000_000;

const MIB_BYTES = 1024 * 1024;
const MAX_MIB = 1_048_576; // 1 TiB ceiling for client-side sanity check
const INSTANCE_NAME_RE = /^[a-z0-9][a-z0-9-]{0,30}$/;
const PARENT_DIR_SEGMENT_RE = /(^|[\\/])\.\.([\\/]|$)/;
const CONTROL_CHAR_RE = /[\u0000-\u001F\u007F]/;
const DIGEST_ALGO_RE = /^[a-z0-9+._-]+$/;
const DIGEST_HEX_RE = /^[0-9a-fA-F]+$/;

const STATIC_VALIDATION_KEYS: Readonly<Record<string, MessageKey>> = {
	'validation.nameRequired': 'validation.nameRequired',
	'validation.nameMax': 'validation.nameMax',
	'validation.nameFormat': 'validation.nameFormat',
	'validation.nodeRequired': 'validation.nodeRequired',
	'validation.imageRequired': 'validation.imageRequired',
	'validation.imageFormat': 'validation.imageFormat',
	'validation.imageStartInvalid': 'validation.imageStartInvalid',
	'validation.imageDigestFormat': 'validation.imageDigestFormat',
	'validation.hostPortRange': 'validation.hostPortRange',
	'validation.dataDirNul': 'validation.dataDirNul',
	'validation.dataDirTraversal': 'validation.dataDirTraversal',
	'validation.cpusRange': 'validation.cpusRange'
};

/**
 * Validates a container image reference (tag and/or digest syntax), returning a stable
 * validation code on error or `null` when valid. Mirrors backend `validate_image_reference`.
 */
export function validateImageReferenceCode(raw: string): string | null {
	const image = raw.trim();
	if (image.length === 0) {
		return 'validation.imageRequired';
	}
	if (image.length > MAX_IMAGE_REF_LEN) {
		return 'validation.imageMaxLen';
	}
	if (/\s/.test(image) || CONTROL_CHAR_RE.test(image)) {
		return 'validation.imageFormat';
	}
	if (
		image.startsWith('/') ||
		image.startsWith('-') ||
		image.startsWith(':') ||
		image.startsWith('@')
	) {
		return 'validation.imageStartInvalid';
	}
	const atIndex = image.indexOf('@');
	if (atIndex >= 0) {
		const repoPart = image.slice(0, atIndex);
		const digestPart = image.slice(atIndex + 1);
		if (repoPart.length === 0 || digestPart.length === 0) {
			return 'validation.imageDigestFormat';
		}
		const colonIndex = digestPart.indexOf(':');
		if (colonIndex <= 0) {
			return 'validation.imageDigestFormat';
		}
		const algo = digestPart.slice(0, colonIndex);
		const hex = digestPart.slice(colonIndex + 1);
		if (!DIGEST_ALGO_RE.test(algo) || !DIGEST_HEX_RE.test(hex)) {
			return 'validation.imageDigestFormat';
		}
	}
	return null;
}

export interface ParsedEnvResult {
	env: Record<string, string>;
	error: string | null;
}

/**
 * Translates a schema validation error code into the active locale.
 * Keeping stable message codes inside Zod allows visible errors to react immediately
 * when the user switches languages.
 */
export function formatValidationError(raw: string): string {
	if (raw === 'validation.imageMaxLen') {
		return t('validation.imageMaxLen', { max: formatNumber(MAX_IMAGE_REF_LEN) });
	}
	if (raw === 'validation.memoryRange') {
		return t('validation.memoryRange', { max: formatNumber(MAX_MIB) });
	}
	if (raw === 'validation.shmRange') {
		return t('validation.shmRange', { max: formatNumber(MAX_MIB) });
	}
	if (raw === 'validation.pidsRange') {
		return t('validation.pidsRange', { max: formatNumber(MAX_PIDS_LIMIT) });
	}
	if (raw.startsWith('validation.envMissingEquals:')) {
		const line = raw.slice('validation.envMissingEquals:'.length);
		return t('validation.envMissingEquals', { line });
	}
	if (raw.startsWith('validation.envInvalidKey:')) {
		const rest = raw.slice('validation.envInvalidKey:'.length);
		const sep = rest.indexOf(':');
		const line = sep >= 0 ? rest.slice(0, sep) : rest;
		const key = sep >= 0 ? rest.slice(sep + 1) : '';
		return t('validation.envInvalidKey', { line, key });
	}
	if (raw.startsWith('validation.envNulValue:')) {
		const rest = raw.slice('validation.envNulValue:'.length);
		const sep = rest.indexOf(':');
		const line = sep >= 0 ? rest.slice(0, sep) : rest;
		const key = sep >= 0 ? rest.slice(sep + 1) : '';
		return t('validation.envNulValue', { line, key });
	}

	const staticKey = STATIC_VALIDATION_KEYS[raw];
	if (staticKey) {
		return t(staticKey);
	}
	return raw;
}

/**
 * Parses multiline `KEY=VALUE` environment variable input, ignoring blank lines.
 */
export function parseEnvLines(raw: string): ParsedEnvResult {
	const env: Record<string, string> = {};
	const lines = raw.split(/\r?\n/);

	for (let i = 0; i < lines.length; i += 1) {
		const line = lines[i] ?? '';
		if (line.trim().length === 0) continue;

		const eqIndex = line.indexOf('=');
		if (eqIndex <= 0) {
			return {
				env: {},
				error: `validation.envMissingEquals:${i + 1}`
			};
		}

		const key = line.slice(0, eqIndex).trim();
		const value = line.slice(eqIndex + 1);

		if (key.length === 0 || /\s/.test(key) || key.includes('=') || key.includes('\0')) {
			return {
				env: {},
				error: `validation.envInvalidKey:${i + 1}:${key}`
			};
		}
		if (value.includes('\0')) {
			return {
				env: {},
				error: `validation.envNulValue:${i + 1}:${key}`
			};
		}

		env[key] = value;
	}

	return { env, error: null };
}

export const createInstanceSchema = z
	.object({
		name: z
			.string()
			.trim()
			.min(1, 'validation.nameRequired')
			.max(31, 'validation.nameMax')
			.regex(INSTANCE_NAME_RE, 'validation.nameFormat'),
		node_id: z.string().trim().min(1, 'validation.nodeRequired'),
		profile: z.enum(['headless', 'desktop']),
		image: z.string().superRefine((val, ctx) => {
			const errorCode = validateImageReferenceCode(val);
			if (errorCode) {
				ctx.addIssue({
					code: 'custom',
					message: errorCode
				});
			}
		}),
		host_port: z
			.string()
			.trim()
			.refine((val) => {
				if (!/^\d+$/.test(val)) return false;
				const parsed = Number(val);
				return Number.isInteger(parsed) && parsed >= 1024 && parsed <= 65535;
			}, 'validation.hostPortRange'),
		configure_advanced: z.boolean(),
		data_dir: z.string(),
		memory_mib: z.string(),
		cpus: z.string(),
		shm_mib: z.string(),
		pids_limit: z.string(),
		env_text: z.string()
	})
	.superRefine((data, ctx) => {
		if (!data.configure_advanced) return;

		const dataDir = data.data_dir.trim();
		if (dataDir.length > 0) {
			if (dataDir.includes('\0')) {
				ctx.addIssue({
					code: 'custom',
					path: ['data_dir'],
					message: 'validation.dataDirNul'
				});
			} else if (PARENT_DIR_SEGMENT_RE.test(dataDir)) {
				ctx.addIssue({
					code: 'custom',
					path: ['data_dir'],
					message: 'validation.dataDirTraversal'
				});
			}
		}

		const memoryRaw = data.memory_mib.trim();
		if (memoryRaw.length > 0) {
			const parsed = Number(memoryRaw);
			if (!/^\d+$/.test(memoryRaw) || !Number.isInteger(parsed) || parsed < 1 || parsed > MAX_MIB) {
				ctx.addIssue({
					code: 'custom',
					path: ['memory_mib'],
					message: 'validation.memoryRange'
				});
			}
		}

		const cpusRaw = data.cpus.trim();
		if (cpusRaw.length > 0) {
			const parsed = Number(cpusRaw);
			if (!Number.isFinite(parsed) || parsed <= 0 || parsed > 256) {
				ctx.addIssue({
					code: 'custom',
					path: ['cpus'],
					message: 'validation.cpusRange'
				});
			}
		}

		const shmRaw = data.shm_mib.trim();
		if (shmRaw.length > 0) {
			const parsed = Number(shmRaw);
			if (!/^\d+$/.test(shmRaw) || !Number.isInteger(parsed) || parsed < 1 || parsed > MAX_MIB) {
				ctx.addIssue({
					code: 'custom',
					path: ['shm_mib'],
					message: 'validation.shmRange'
				});
			}
		}

		const pidsRaw = data.pids_limit.trim();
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

		const envRaw = data.env_text.trim();
		if (envRaw.length > 0) {
			const parsed = parseEnvLines(envRaw);
			if (parsed.error) {
				ctx.addIssue({
					code: 'custom',
					path: ['env_text'],
					message: parsed.error
				});
			}
		}
	});

export type CreateInstanceFormData = z.infer<typeof createInstanceSchema>;

export function createDefaultInstanceForm(defaultNodeId = ''): CreateInstanceFormData {
	return {
		name: '',
		node_id: defaultNodeId,
		profile: 'headless',
		image: DEFAULT_HERMES_IMAGE,
		host_port: DEFAULT_HOST_PORT,
		configure_advanced: false,
		data_dir: '',
		memory_mib: '',
		cpus: '',
		shm_mib: '',
		pids_limit: '',
		env_text: ''
	};
}

/**
 * Converts validated form values into the generated `CreateInstanceRequest` payload,
 * omitting empty optional fields.
 */
export function buildCreateInstanceRequest(data: CreateInstanceFormData): CreateInstanceRequest {
	const request: CreateInstanceRequest = {
		name: data.name.trim(),
		node_id: data.node_id.trim(),
		profile: data.profile,
		image: data.image.trim(),
		host_port: Number(data.host_port.trim())
	};

	if (data.configure_advanced) {
		const dataDir = data.data_dir.trim();
		if (dataDir.length > 0) {
			request.data_dir = dataDir;
		}

		const memoryRaw = data.memory_mib.trim();
		if (memoryRaw.length > 0) {
			request.memory_bytes = Math.round(Number(memoryRaw) * MIB_BYTES);
		}

		const cpusRaw = data.cpus.trim();
		if (cpusRaw.length > 0) {
			request.cpus = Number(cpusRaw);
		}

		const shmRaw = data.shm_mib.trim();
		if (shmRaw.length > 0) {
			request.shm_bytes = Math.round(Number(shmRaw) * MIB_BYTES);
		}

		const pidsRaw = data.pids_limit.trim();
		if (pidsRaw.length > 0) {
			request.pids_limit = Number(pidsRaw);
		}

		const envRaw = data.env_text.trim();
		if (envRaw.length > 0) {
			const parsed = parseEnvLines(envRaw);
			if (!parsed.error && Object.keys(parsed.env).length > 0) {
				request.env = parsed.env;
			}
		}
	}

	return request;
}
