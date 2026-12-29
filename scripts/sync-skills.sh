#!/usr/bin/env bash
# Refresh vendored project skills from the local Hermes skill snapshot and relink .agents/skills.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SRC_RUST="${HOME}/.hermes/skills/rust"
SRC_UI="${HOME}/.hermes/skills/software-development/shadcn-dense-ui-theme"
SRC_BINARY="${HOME}/.hermes/skills/software-development/rust-sveltekit-single-binary"
SRC_SUPERPOWERS="${HOME}/.hermes/plugins/superpowers/skills"

mkdir -p "${ROOT}/docs/skills/rust" "${ROOT}/docs/skills/superpowers" "${ROOT}/.agents/skills"
cp -R "${SRC_RUST}/." "${ROOT}/docs/skills/rust/"
cp -R "${SRC_UI}" "${ROOT}/docs/skills/shadcn-dense-ui-theme"
cp -R "${SRC_BINARY}" "${ROOT}/docs/skills/rust-sveltekit-single-binary"
cp -R "${SRC_SUPERPOWERS}/." "${ROOT}/docs/skills/superpowers/"

rm -rf "${ROOT}/.agents/skills"
mkdir -p "${ROOT}/.agents/skills"
for d in "${ROOT}"/docs/skills/rust/*/; do
  name="$(basename "${d}")"
  ln -s "../../docs/skills/rust/${name}" "${ROOT}/.agents/skills/${name}"
done
ln -s "../../docs/skills/shadcn-dense-ui-theme" "${ROOT}/.agents/skills/shadcn-dense-ui-theme"
ln -s "../../docs/skills/rust-sveltekit-single-binary" "${ROOT}/.agents/skills/rust-sveltekit-single-binary"
for d in "${ROOT}"/docs/skills/superpowers/*/; do
  name="$(basename "${d}")"
  ln -s "../../docs/skills/superpowers/${name}" "${ROOT}/.agents/skills/${name}"
done

echo "Rust skills: $(find "${ROOT}/docs/skills/rust" -mindepth 1 -maxdepth 1 -type d | wc -l | tr -d ' ')"
echo "Superpowers skills: $(find "${ROOT}/docs/skills/superpowers" -mindepth 1 -maxdepth 1 -type d | wc -l | tr -d ' ')"
echo "Linked skills: $(find "${ROOT}/.agents/skills" -mindepth 1 -maxdepth 1 -type l | wc -l | tr -d ' ')"
