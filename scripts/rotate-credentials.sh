#!/usr/bin/env bash
# Safe credential generator/rotation helper for Backplane admin password and agent token.
# Writes new secrets to mode 0600 files under ~/.hermes/secrets/backplane-* using openssl.
# Never reads or prints old or new secret values, and never overwrites without --force.
set -euo pipefail
umask 077

SECRETS_DIR="${BACKPLANE_SECRETS_DIR:-${HOME}/.hermes/secrets}"
ROTATE_ADMIN=0
ROTATE_AGENT=0
FORCE=0
TMP_FILE=""

cleanup() {
  if [ -n "$TMP_FILE" ] && [ -e "$TMP_FILE" ]; then
    rm -f "$TMP_FILE"
  fi
}
trap cleanup EXIT

usage() {
  cat <<'EOF'
Usage: bash scripts/rotate-credentials.sh [--admin] [--agent] [--all] [--force] [--output-dir DIR]

Safely generates new Backplane credentials using openssl into mode 0600 files
under ~/.hermes/secrets/backplane-* without printing old or new secret values.

Options:
  --admin           Generate a new admin password (~/.hermes/secrets/backplane-admin-password).
  --agent           Generate a new agent token (~/.hermes/secrets/backplane-agent-token).
  --all             Generate both admin password and agent token (default if neither flag is set).
  --force           Allow overwriting existing secret files atomically.
  --output-dir DIR  Override output directory (default: ~/.hermes/secrets).
  -h, --help        Show this help message.
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --admin)
      ROTATE_ADMIN=1
      shift
      ;;
    --agent)
      ROTATE_AGENT=1
      shift
      ;;
    --all)
      ROTATE_ADMIN=1
      ROTATE_AGENT=1
      shift
      ;;
    --force)
      FORCE=1
      shift
      ;;
    --output-dir)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        printf 'ERROR: --output-dir requires a non-empty path\n' >&2
        exit 2
      fi
      SECRETS_DIR="$2"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      printf 'ERROR: unknown argument: %s\n' "$1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [ "$ROTATE_ADMIN" -eq 0 ] && [ "$ROTATE_AGENT" -eq 0 ]; then
  ROTATE_ADMIN=1
  ROTATE_AGENT=1
fi

if ! command -v openssl >/dev/null 2>&1; then
  printf 'ERROR: openssl is required to generate cryptographic secrets\n' >&2
  exit 1
fi

case "$SECRETS_DIR" in
  *..*)
    printf 'ERROR: output directory must not contain ".." segments: %s\n' "$SECRETS_DIR" >&2
    exit 2
    ;;
esac

if [ -L "$SECRETS_DIR" ]; then
  printf 'ERROR: refusing to use symlink as secrets directory: %s\n' "$SECRETS_DIR" >&2
  exit 1
fi

ADMIN_FILE="${SECRETS_DIR}/backplane-admin-password"
AGENT_FILE="${SECRETS_DIR}/backplane-agent-token"

TARGETS=()
if [ "$ROTATE_ADMIN" -eq 1 ]; then
  TARGETS+=("$ADMIN_FILE")
fi
if [ "$ROTATE_AGENT" -eq 1 ]; then
  TARGETS+=("$AGENT_FILE")
fi

# Validate all targets before creating or overwriting anything.
for target in "${TARGETS[@]}"; do
  if [ -L "$target" ]; then
    printf 'ERROR: refusing to write through symlink: %s\n' "$target" >&2
    exit 1
  fi
  if [ -e "$target" ] && [ "$FORCE" -ne 1 ]; then
    printf 'ERROR: target already exists: %s\n' "$target" >&2
    printf 'Refusing to overwrite without --force. Existing secret was not read or modified.\n' >&2
    exit 1
  fi
done

mkdir -p "$SECRETS_DIR"
chmod 0700 "$SECRETS_DIR"

write_secret_file() {
  local target="$1"
  local kind="$2"

  TMP_FILE="$(mktemp "${SECRETS_DIR}/.backplane-rotate.XXXXXX")"
  chmod 0600 "$TMP_FILE"

  case "$kind" in
    admin)
      # 288 bits of entropy in URL/Basic-safe base64url (no ':', whitespace, or shell metacharacters).
      {
        openssl rand -base64 36 | tr '+/' '-_' | tr -d '=\n'
        printf '\n'
      } > "$TMP_FILE"
      ;;
    agent)
      # 256 bits of entropy in lowercase hex for Bearer authentication.
      openssl rand -hex 32 > "$TMP_FILE"
      ;;
    *)
      printf 'ERROR: internal unknown secret kind: %s\n' "$kind" >&2
      exit 1
      ;;
  esac

  if [ ! -s "$TMP_FILE" ]; then
    printf 'ERROR: generated secret was empty for %s\n' "$target" >&2
    exit 1
  fi

  chmod 0600 "$TMP_FILE"
  mv -f "$TMP_FILE" "$target"
  TMP_FILE=""
  chmod 0600 "$target"
}

if [ "$ROTATE_ADMIN" -eq 1 ]; then
  write_secret_file "$ADMIN_FILE" "admin"
  printf 'Wrote new admin password (mode 0600): %s\n' "$ADMIN_FILE"
fi

if [ "$ROTATE_AGENT" -eq 1 ]; then
  write_secret_file "$AGENT_FILE" "agent"
  printf 'Wrote new agent token    (mode 0600): %s\n' "$AGENT_FILE"
fi

cat <<EOF

Secret values were NOT printed to stdout. Apply the rotated credentials safely:

1. Back up current env files (keep 0600 permissions) before editing:
   umask 077
   cp /home/somhairle/backplane/backplane.env "${SECRETS_DIR}/backplane.env.bak.\$(date +%Y%m%d%H%M%S)"
   cp /home/somhairle/backplane/agent.env     "${SECRETS_DIR}/agent.env.bak.\$(date +%Y%m%d%H%M%S)"

2. Apply rotated credentials to Backplane env files (mode 0600):
EOF

if [ "$ROTATE_ADMIN" -eq 1 ]; then
  printf '   - In /home/somhairle/backplane/backplane.env, update BACKPLANE_ADMIN_PASSWORD from: %s\n' "$ADMIN_FILE"
fi
if [ "$ROTATE_AGENT" -eq 1 ]; then
  printf '   - In /home/somhairle/backplane/backplane.env, update BACKPLANE_AGENT_TOKEN from:    %s\n' "$AGENT_FILE"
  printf '   - In /home/somhairle/backplane/agent.env (and any remote agents), update BACKPLANE_AGENT_TOKEN from: %s\n' "$AGENT_FILE"
fi

cat <<'EOF'

3. Ensure file permissions remain restricted:
   chmod 0600 /home/somhairle/backplane/backplane.env /home/somhairle/backplane/agent.env

4. Restart Backplane services and verify health without printing secrets:
   systemctl --user restart backplane-control.service backplane-agent.service
   systemctl --user status backplane-control.service backplane-agent.service --no-pager
   curl -fsS http://127.0.0.1:8787/healthz

5. Store the updated admin credential in your password manager, verify old credentials
   return HTTP 401, remove temporary .bak files once verified, and run:
   bash scripts/security-preflight.sh
EOF
