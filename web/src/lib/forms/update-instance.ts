import { z } from 'zod';
import type { UpdateInstanceRequest } from '$lib/api/generated/types.gen';
import {
	DEFAULT_HERMES_IMAGE,
	formatValidationError,
	validateImageReferenceCode
} from '$lib/forms/create-instance';

export const updateInstanceSchema = z.object({
	image: z.string().superRefine((val, ctx) => {
		const errorCode = validateImageReferenceCode(val);
		if (errorCode) {
			ctx.addIssue({
				code: 'custom',
				message: errorCode
			});
		}
	})
});

export type UpdateInstanceFormData = z.infer<typeof updateInstanceSchema>;

export function createDefaultUpdateForm(currentImage = ''): UpdateInstanceFormData {
	const trimmed = currentImage.trim();
	return {
		image: trimmed.length > 0 ? trimmed : DEFAULT_HERMES_IMAGE
	};
}

export function buildUpdateInstanceRequest(data: UpdateInstanceFormData): UpdateInstanceRequest {
	return {
		image: data.image.trim()
	};
}

export function formatUpdateValidationError(raw: string): string {
	return formatValidationError(raw);
}
