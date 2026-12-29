import tailwindcss from '@tailwindcss/vite';
import adapter from '@sveltejs/adapter-static';
import { sveltekit } from '@sveltejs/kit/vite';
import { defineConfig } from 'vite';

export default defineConfig({
	plugins: [
		tailwindcss(),
		sveltekit({
			// SvelteKit 3 removed the implicit $lib alias; vendored shadcn-svelte imports still rely on it.
			alias: {
				$lib: 'src/lib'
			},
			compilerOptions: {
				// Force runes mode for the project, except for libraries. Can be removed in svelte 6.
				runes: ({ filename }) =>
					filename.split(/[/\\]/).includes('node_modules') ? undefined : true
			},
			// Static SPA: the Rust control plane serves index.html for extensionless routes.
			adapter: adapter({
				fallback: 'index.html'
			})
		})
	],
	// Local development forwards API and health traffic to the default control-plane bind.
	server: {
		proxy: {
			'/api': {
				target: 'http://127.0.0.1:8080',
				changeOrigin: true
			},
			'/healthz': {
				target: 'http://127.0.0.1:8080',
				changeOrigin: true
			}
		}
	}
});
