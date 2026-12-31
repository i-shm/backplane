export type ConsoleTheme = 'dark' | 'light';

export const THEME_STORAGE_KEY = 'backplane.theme';

function isConsoleTheme(value: unknown): value is ConsoleTheme {
	return value === 'dark' || value === 'light';
}

function detectInitialTheme(): ConsoleTheme {
	if (typeof window !== 'undefined') {
		try {
			const stored = window.localStorage.getItem(THEME_STORAGE_KEY);
			if (isConsoleTheme(stored)) {
				return stored;
			}
		} catch {
			// Ignore storage errors in restricted environments.
		}
	}
	return 'light';
}

function syncDocumentTheme(next: ConsoleTheme): void {
	if (typeof document === 'undefined' || !document.documentElement) return;
	const root = document.documentElement;
	root.classList.remove('dark', 'light');
	root.classList.add(next);
	const themeMeta = document.querySelector('meta[name="theme-color"]');
	if (themeMeta) {
		themeMeta.setAttribute('content', next === 'dark' ? '#0b0d10' : '#ffffff');
	}
}

class ConsoleThemeState {
	#current = $state<ConsoleTheme>(detectInitialTheme());

	constructor() {
		syncDocumentTheme(this.#current);
	}

	get current(): ConsoleTheme {
		return this.#current;
	}

	init(): void {
		syncDocumentTheme(this.#current);
	}

	set(next: ConsoleTheme): void {
		if (!isConsoleTheme(next)) return;
		this.#current = next;
		syncDocumentTheme(next);
		if (typeof window !== 'undefined') {
			try {
				window.localStorage.setItem(THEME_STORAGE_KEY, next);
			} catch {
				// Ignore storage write errors.
			}
		}
	}

	toggle(): void {
		this.set(this.#current === 'dark' ? 'light' : 'dark');
	}
}

export const consoleTheme = new ConsoleThemeState();
