#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "${ROOT_DIR}"

echo "Exporting OpenAPI 3.1 schema to openapi.json..."
cargo run -p backplane-control --bin backplane-openapi -- --out "${ROOT_DIR}/openapi.json"

if [[ ! -s "${ROOT_DIR}/openapi.json" ]]; then
  echo "ERROR: openapi.json was not generated or is empty." >&2
  exit 1
fi

if [[ ! -f "${ROOT_DIR}/web/package.json" ]]; then
  echo "ERROR: web/package.json does not exist yet; cannot run @hey-api/openapi-ts SDK generation." >&2
  exit 1
fi

if ! command -v pnpm >/dev/null 2>&1; then
  echo "ERROR: pnpm is not installed; cannot run @hey-api/openapi-ts SDK generation." >&2
  exit 1
fi

echo "Generating TypeScript SDK and TanStack Query options via @hey-api/openapi-ts..."
pnpm --dir "${ROOT_DIR}/web" exec openapi-ts

if [[ ! -d "${ROOT_DIR}/web/src/lib/api/generated" ]]; then
  echo "ERROR: expected generated SDK directory web/src/lib/api/generated was not created." >&2
  exit 1
fi

echo "OpenAPI and TypeScript SDK generation completed."
