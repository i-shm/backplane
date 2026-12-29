import { z } from 'zod';
import type { CreateInstanceRequest } from '$lib/api/generated/types.gen';

export const DEFAULT_HERMES_IMAGE = 'docker.io/nousresearch/hermes-agent:v1.1.2-desktop';
export const DEFAULT_HOST_PORT = '19122';

const MIB_BYTES = 1024 * 1024;
const MAX_MIB = 1_048_576; // 1 TiB ceiling for client-side sanity check
const INSTANCE_NAME_RE = /^[a-z0-9][a-z0-9-]{0,30}$/;
const PARENT_DIR_SEGMENT_RE = /(^|[\\/])\.\.([\\/]|$)/;

export interface ParsedEnvResult {
	env: Record<string, string>;
	error: string | null;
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
				error: `Line ${i + 1}: expected KEY=VALUE format.`
			};
		}

		const key = line.slice(0, eqIndex).trim();
		const value = line.slice(eqIndex + 1);

		if (key.length === 0 || /\s/.test(key) || key.includes('=') || key.includes('\0')) {
			return {
				env: {},
				error: `Line ${i + 1}: invalid environment variable name "${key}".`
			};
		}
		if (value.includes('\0')) {
			return {
				env: {},
				error: `Line ${i + 1}: value for "${key}" must not contain NUL bytes.`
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
			.min(1, 'Instance name is required.')
			.max(31, 'Instance name must be at most 31 characters.')
			.regex(
				INSTANCE_NAME_RE,
				'Use lowercase letters, digits, and hyphens; start with a letter or digit.'
			),
		node_id: z.string().trim().min(1, 'Select a target node.'),
		image: z
			.string()
			.trim()
			.min(1, 'Container image is required.')
			.refine(
				(val) => !/\s/.test(val) && !val.includes('\0'),
				'Container image must not contain whitespace or NUL bytes.'
			),
		host_port: z
			.string()
			.trim()
			.refine((val) => {
				if (!/^\d+$/.test(val)) return false;
				const parsed = Number(val);
				return Number.isInteger(parsed) && parsed >= 1024 && parsed <= 65535;
			}, 'Host port must be an integer between 1024 and 65535.'),
		configure_advanced: z.boolean(),
		data_dir: z.string(),
		memory_mib: z.string(),
		cpus: z.string(),
		shm_mib: z.string(),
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
					message: 'Data directory must not contain NUL bytes.'
				});
			} else if (PARENT_DIR_SEGMENT_RE.test(dataDir)) {
				ctx.addIssue({
					code: 'custom',
					path: ['data_dir'],
					message: 'Data directory must not contain parent ("..") path traversal.'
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
					message: `Memory limit must be a whole number between 1 and ${MAX_MIB} MiB.`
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
					message: 'CPU quota must be a positive number (for example 1.5).'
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
					message: `/dev/shm size must be a whole number between 1 and ${MAX_MIB} MiB.`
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
		image: DEFAULT_HERMES_IMAGE,
		host_port: DEFAULT_HOST_PORT,
		configure_advanced: false,
		data_dir: '',
		memory_mib: '',
		cpus: '',
		shm_mib: '',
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
