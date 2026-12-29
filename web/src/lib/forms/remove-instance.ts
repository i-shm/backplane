import { z } from 'zod';
import type { RemoveInstanceRequest } from '$lib/api/generated/types.gen';
import { t } from '$lib/i18n';

export type RemoveChoice = 'delete_keep' | 'delete_all' | 'archive' | 'export';

export const removeInstanceSchema = z
	.object({
		choice: z.enum(['delete_keep', 'delete_all', 'archive', 'export']),
		archive_delete_data: z.boolean(),
		confirm_name: z.string(),
		expected_name: z.string()
	})
	.superRefine((data, ctx) => {
		if (data.choice === 'delete_all' && data.confirm_name.trim() !== data.expected_name) {
			ctx.addIssue({
				code: 'custom',
				path: ['confirm_name'],
				message: 'removeDialog.validation.confirmNameMismatch'
			});
		}
	});

export type RemoveInstanceFormData = z.infer<typeof removeInstanceSchema>;

export function createDefaultRemoveForm(expectedName = ''): RemoveInstanceFormData {
	return {
		choice: 'delete_keep',
		archive_delete_data: false,
		confirm_name: '',
		expected_name: expectedName
	};
}

export function buildRemoveInstanceRequest(data: RemoveInstanceFormData): RemoveInstanceRequest {
	switch (data.choice) {
		case 'delete_keep':
			return { mode: 'delete', delete_data: false };
		case 'delete_all':
			return { mode: 'delete', delete_data: true };
		case 'archive':
			return { mode: 'archive', delete_data: data.archive_delete_data };
		case 'export':
			return { mode: 'export', delete_data: false };
	}
}

export function formatRemoveValidationError(raw: string, expectedName: string): string {
	if (raw === 'removeDialog.validation.confirmNameMismatch') {
		return t('removeDialog.validation.confirmNameMismatch', { name: expectedName });
	}
	return raw;
}
