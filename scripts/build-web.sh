#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WEB_DIR="${ROOT_DIR}/web"
BUILD_DIR="${WEB_DIR}/build"
INDEX_FILE="${BUILD_DIR}/index.html"

ensure_placeholder() {
  mkdir -p "${BUILD_DIR}"
  touch "${BUILD_DIR}/.gitkeep"
  if [[ ! -f "${INDEX_FILE}" ]]; then
    cat > "${INDEX_FILE}" <<'EOF'
<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>Backplane</title>
</head>
<body>
  <main id="app">
    <h1>Backplane Control Plane</h1>
    <p>Web console assets have not been built yet. Run <code>scripts/build-web.sh</code> once the SvelteKit frontend is available.</p>
  </main>
</body>
</html>
EOF
  fi
}

if [[ -f "${WEB_DIR}/package.json" ]]; then
  if command -v pnpm >/dev/null 2>&1; then
    echo "Building SvelteKit static console in ${WEB_DIR}..."
    pnpm --dir "${WEB_DIR}" build
    if [[ ! -f "${INDEX_FILE}" ]]; then
      echo "ERROR: pnpm build succeeded but ${INDEX_FILE} was not produced." >&2
      exit 1
    fi
    touch "${BUILD_DIR}/.gitkeep"
    exit 0
  fi

  if [[ -f "${INDEX_FILE}" ]]; then
    echo "ERROR: pnpm is not installed; refusing to treat existing ${INDEX_FILE} as a fresh web build." >&2
    exit 1
  fi

  echo "ERROR: pnpm is not installed and ${INDEX_FILE} is missing. Install pnpm or run on a machine with Node/pnpm to build web/." >&2
  exit 1
fi

echo "web/package.json not found yet; ensuring placeholder ${INDEX_FILE} for Rust static embedding."
ensure_placeholder
