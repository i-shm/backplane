import { en, type MessageDictionary, type MessageKey } from './en.js';
import { zhCN } from './zh-CN.js';

export type Locale = 'en' | 'zh-CN';
export const SUPPORTED_LOCALES: ReadonlyArray<Locale> = ['en', 'zh-CN'];
export const LOCALE_STORAGE_KEY = 'backplane.locale';

export type TranslateParams = Record<string, string | number>;

const DICTIONARIES: Record<Locale, MessageDictionary> = {
	en,
	'zh-CN': zhCN
};

export function isLocale(value: unknown): value is Locale {
	return value === 'en' || value === 'zh-CN';
}

export function detectInitialLocale(): Locale {
	if (typeof window !== 'undefined') {
		try {
			const stored = window.localStorage.getItem(LOCALE_STORAGE_KEY);
			if (isLocale(stored)) {
				return stored;
			}
		} catch {
			// Ignore localStorage access failures in restricted browsing modes.
		}
	}
	if (typeof navigator !== 'undefined') {
		const primary = (navigator.language || '').toLowerCase();
		if (primary.startsWith('zh')) {
			return 'zh-CN';
		}
	}
	return 'en';
}

function syncDocumentLang(next: Locale): void {
	if (typeof document !== 'undefined' && document.documentElement) {
		document.documentElement.lang = next;
	}
}

function interpolate(template: string, params?: TranslateParams): string {
	if (!params) return template;
	return template.replace(/\{([a-zA-Z0-9_]+)\}/g, (match, token: string) => {
		const value = params[token];
		return value !== undefined ? String(value) : match;
	});
}

class I18nState {
	#locale = $state<Locale>(detectInitialLocale());

	constructor() {
		syncDocumentLang(this.#locale);
	}

	get locale(): Locale {
		return this.#locale;
	}

	init(): void {
		syncDocumentLang(this.#locale);
	}

	setLocale(next: Locale): void {
		if (!isLocale(next)) return;
		this.#locale = next;
		syncDocumentLang(next);
		if (typeof window !== 'undefined') {
			try {
				window.localStorage.setItem(LOCALE_STORAGE_KEY, next);
			} catch {
				// Ignore localStorage write failures.
			}
		}
	}

	t(key: MessageKey, params?: TranslateParams): string {
		const dict = DICTIONARIES[this.#locale] ?? en;
		const template = dict[key] ?? en[key];
		return interpolate(template, params);
	}
}

export const i18n = new I18nState();

export function getLocale(): Locale {
	return i18n.locale;
}

export function setLocale(next: Locale): void {
	i18n.setLocale(next);
}

export function t(key: MessageKey, params?: TranslateParams): string {
	return i18n.t(key, params);
}

/**
 * Reactive locale handle for templates and `$derived` expressions.
 */
export const locale = {
	get current(): Locale {
		return i18n.locale;
	}
};
