# Vendor UI migration and preset reinitialization

Use this when a shadcn-svelte app has project edits inside `$lib/components/ui` and needs a clean wrapper layer plus a preset reset.

## 1. Inventory before changing anything

```bash
python3 - <<'PY'
import re, glob, collections
mods = collections.Counter()
for f in glob.glob('apps/web/src/**/*.svelte', recursive=True) + glob.glob('apps/web/src/**/*.ts', recursive=True):
    if '/components/ui/' in f or '/components/app/' in f:
        continue
    s = open(f).read()
    for m in re.finditer(r'\$lib/components/ui/([a-z0-9-]+)', s):
        mods[m.group(1)] += 1
print(mods)
PY
```

Inspect the actual diffs against a freshly generated copy before assuming a component is customized. Compact button sizes may already be registry defaults; table density, localized labels and extra variants are usually the real project deltas.

## 2. Add the wrapper layer first

- Create `$lib/components/app/<name>/index.ts` for every module used outside `ui`.
- Use `export * from '$lib/components/ui/<name>'` for unchanged modules.
- Add real wrappers only where a project default exists. For a dense table, wrap `Cell` and `Head` and pass `class='px-2 py-1'` / `class='h-8 px-2'` through `cn`, preserving `ref`, `children` and rest props.
- Rewrite business imports from `$lib/components/ui/*` to `$lib/components/app/*`. Internal imports inside `ui` and `app` may stay on `ui`.
- Add an ESLint restricted-import rule for business files. Exclude `src/lib/components/ui/**` and `src/lib/components/app/**` from that rule so the wrappers can import the vendor layer.
- Run `svelte-check` and commit this layer before running the initializer.

## 3. Run the preset initializer

Run it in an isolated worktree or copy, not in a shared working tree that another session may change.

```bash
cd apps/web
export PATH="$HOME/.hermes/tools/node-24.22.3-darwin-x64/bin:$PATH"
printf '\n\n' | pnpm dlx shadcn-svelte@1.7.2 init \
  --preset <preset-code> \
  --reinstall \
  --skip-preflight \
  --no-deps-install \
  --css src/routes/layout.css \
  --components-alias '$lib/components' \
  --lib-alias '$lib' \
  --utils-alias '$lib/utils' \
  --hooks-alias '$lib/hooks' \
  --ui-alias '$lib/components/ui'
```

Do not pipe `yes` into this command. The CSS-path and alias prompts are text inputs, so repeated `y` characters accumulate into the path and the process loops; pass the documented flags instead. Keep the command's full output and exit status.

`init` may reinstall the whole component inventory, not just a few files. It can overwrite theme tokens and generated component source while preserving existing custom `@layer components` blocks in the global stylesheet. Treat that as a reviewed migration, not a small edit.

`apply --only theme` applies colors/radius but does not bring a style's component density. A full apply overwrites project-specific component source and is the wrong tool once wrappers exist.

## 4. Install and reconcile dependencies

- Run the package install that the new generated components require; do not assume `--no-deps-install` left the app buildable.
- A preset may switch icon library and fonts. Decide explicitly whether to keep them; do not silently accept a vendor icon set that conflicts with business components still importing Lucide.
- A regenerated chart component may require a newer `<chart-library>` API than the pinned version. Either update the library and adapt the project's chart call sites, or keep the project's old chart component and pin the compatible library version. Verify with `svelte-check`; a successful build alone may not catch the runtime contract.

## 5. Normalize colors

- Map `--primary`, `--accent`, `--chart-*` and every `--sidebar-*` token to the project's neutral/semantic palette. A preset's teal primary or tinted sidebar is not a project requirement.
- Audit page-level `<style>` blocks in routes and business components for literal hex/rgb colors, gradients, `border-radius` and shadows. `init` does not rewrite them; a neutral `layout.css` can still produce a teal, rounded login page. Convert them to semantic tokens and `var(--radius)` or remove the decorative rules.
- After init, check computed `--radius-*` and the rendered control radius. A page-scoped literal radius overrides the global token even when `--radius` is `0rem`.
- For a monochrome workbench, set `--sidebar` to `var(--background)`, `--sidebar-accent` to `var(--accent)`, and so on; do not keep a separate decorative sidebar hue.
- Keep only semantic status colors (success/warning/danger/info). Remove decorative gradients and tinted surfaces.
- Check `components.json` after init: `style`, `baseColor`, `iconLibrary` and `menuAccent` may all have changed.

## 6. Verify

```bash
pnpm check
pnpm lint
pnpm build
```

Then exercise the real authenticated pages. Check Tabs active state, Table/Head/Cell density, Dialog close behavior and Button sizes after reinitialization. A clean build or a rendered login page does not prove the regenerated components and wrappers compose correctly.

On a detail route, inspect the parent sidebar item's `data-active` value. A reinitialized Sidebar can leave it false when the active check only matches `/` while the current path is `/patients/:id`; extend the `isActive` match to the parent path and verify the selected background actually renders.
