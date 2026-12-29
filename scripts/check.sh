#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "${ROOT_DIR}"

echo "==> [1/6] Ensuring embedded web assets exist..."
bash "${ROOT_DIR}/scripts/build-web.sh"

echo "==> [2/6] Checking Rust formatting..."
cargo fmt --all -- --check

echo "==> [3/6] Running Clippy across workspace..."
cargo clippy --workspace --all-targets -- -D warnings

echo "==> [4/6] Running Rust workspace tests..."
cargo test --workspace

echo "==> [5/6] Checking and building SvelteKit web console..."
if [[ ! -f "${ROOT_DIR}/web/package.json" ]]; then
  echo "ERROR: web/package.json is not present yet; frontend check/build and SDK drift checks cannot pass until the SvelteKit pass is complete." >&2
  exit 1
fi
if ! command -v pnpm >/dev/null 2>&1; then
  echo "ERROR: pnpm is not installed; cannot run web check/build." >&2
  exit 1
fi
pnpm --dir "${ROOT_DIR}/web" check
pnpm --dir "${ROOT_DIR}/web" build

echo "==> [6/6] Regenerating OpenAPI/SDK and checking for contract drift..."
bash "${ROOT_DIR}/scripts/gen-sdk.sh"

if ! git diff --exit-code -- openapi.json web/src/lib/api/generated; then
  echo "ERROR: generated OpenAPI spec or TypeScript SDK has uncommitted drift. Run scripts/gen-sdk.sh and commit the updated files." >&2
  exit 1
fi

echo "All Phase 1 verification checks passed."
