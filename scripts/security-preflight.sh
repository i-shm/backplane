#!/usr/bin/env bash
# Read-only host and repository security preflight audit for Backplane.
# Never prints secret values; emits only [PASS], [WARN], and [FAIL] statuses.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="${BACKPLANE_REPO_ROOT:-$(cd "${SCRIPT_DIR}/.." && pwd)}"
BACKPLANE_PORTS="${BACKPLANE_PORTS:-8787}"
BACKPLANE_CHECK_URL="${BACKPLANE_CHECK_URL:-${BACKPLANE_ADMIN_URL:-}}"
BACKPLANE_AUDIT_DIRS="${BACKPLANE_AUDIT_DIRS:-}"
STRICT=0

PASS_COUNT=0
WARN_COUNT=0
FAIL_COUNT=0

usage() {
  cat <<'EOF'
Usage: bash scripts/security-preflight.sh [--strict] [--help]

Read-only host and repository security audit for Backplane.
Emits only [PASS], [WARN], or [FAIL] statuses and never prints secret values.

Options:
  --strict    Exit non-zero if any [WARN] or [FAIL] is reported (default: fail on [FAIL] only).
  -h, --help  Show this help message.

Environment variables:
  BACKPLANE_PORTS       Space-separated Backplane origin TCP port(s) to check (default: "8787").
  BACKPLANE_CHECK_URL   Optional HTTPS URL (e.g. https://admin.backplane.example.com/healthz)
                        to verify TLS >= 1.2 and security headers via curl.
  BACKPLANE_AUDIT_DIRS  Optional colon-separated list of host directories to check for
                        world-readable secret/backup paths.
  BACKPLANE_REPO_ROOT   Optional path to repository root for plaintext token scanning.
EOF
}

for arg in "$@"; do
  case "$arg" in
    --strict)
      STRICT=1
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      printf '[FAIL] cli: unknown argument: %s\n' "$arg" >&2
      exit 2
      ;;
  esac
done

pass() {
  PASS_COUNT=$((PASS_COUNT + 1))
  printf '[PASS] %s: %s\n' "$1" "$2"
}

warn() {
  WARN_COUNT=$((WARN_COUNT + 1))
  printf '[WARN] %s: %s\n' "$1" "$2"
}

fail() {
  FAIL_COUNT=$((FAIL_COUNT + 1))
  printf '[FAIL] %s: %s\n' "$1" "$2"
}

is_loopback_host() {
  local host="$1"
  case "$host" in
    127.*|"::1"|"[::1]"|"localhost"|"127.0.0.1%lo"|"[::1]%lo")
      return 0
      ;;
    *)
      return 1
      ;;
  esac
}

# 1. Check Backplane listening ports are bound strictly to loopback.
check_loopback_ports() {
  local listen_addrs=""
  local tool_used=""

  if command -v ss >/dev/null 2>&1; then
    tool_used="ss"
    listen_addrs="$(ss -tlnH 2>/dev/null | awk '{print $4}' || true)"
  elif command -v lsof >/dev/null 2>&1; then
    tool_used="lsof"
    listen_addrs="$(lsof -nP -iTCP -sTCP:LISTEN 2>/dev/null | awk '/\(LISTEN\)/ {print $(NF-1)}' || true)"
  elif command -v netstat >/dev/null 2>&1; then
    tool_used="netstat"
    listen_addrs="$(netstat -tln 2>/dev/null | awk 'NR>2 && $1 ~ /^tcp/ {print $4}' || true)"
  else
    warn "loopback-bind" "no socket inspection tool (ss, lsof, netstat) available"
    return 0
  fi

  local any_port_found=0
  local port=""
  for port in $BACKPLANE_PORTS; do
    local port_found=0
    local exposed_hosts=""
    local entry=""
    while IFS= read -r entry; do
      [ -z "$entry" ] && continue
      case "$entry" in
        *:"$port")
          port_found=1
          any_port_found=1
          local host="${entry%:*}"
          if ! is_loopback_host "$host"; then
            if [ -z "$exposed_hosts" ]; then
              exposed_hosts="$host"
            else
              exposed_hosts="${exposed_hosts}, ${host}"
            fi
          fi
          ;;
      esac
    done <<< "$listen_addrs"

    if [ "$port_found" -eq 1 ]; then
      if [ -n "$exposed_hosts" ]; then
        fail "loopback-bind" "TCP port ${port} is bound to non-loopback address (${exposed_hosts}) via ${tool_used}"
      else
        pass "loopback-bind" "TCP port ${port} is bound to loopback only (via ${tool_used})"
      fi
    fi
  done

  if [ "$any_port_found" -eq 0 ]; then
    warn "loopback-bind" "no active TCP listener found on configured Backplane port(s): ${BACKPLANE_PORTS}"
  fi
}

# 2. Check no running Podman container mounts a Podman or Docker socket.
check_podman_mounts() {
  if ! command -v podman >/dev/null 2>&1; then
    warn "podman-socket" "podman CLI not installed; cannot inspect running container mounts"
    return 0
  fi

  local container_ids=""
  if ! container_ids="$(podman ps -q 2>/dev/null)"; then
    warn "podman-socket" "unable to query running containers via podman ps"
    return 0
  fi

  if [ -z "$container_ids" ]; then
    pass "podman-socket" "no running Podman containers found"
    return 0
  fi

  local offending=""
  local checked=0
  local cid=""
  while IFS= read -r cid; do
    [ -z "$cid" ] && continue
    checked=$((checked + 1))
    local line=""
    line="$(podman inspect --format '{{.Name}}|{{range .Mounts}}{{.Source}} {{.Destination}} {{end}}' "$cid" 2>/dev/null || true)"
    [ -z "$line" ] && continue
    local cname="${line%%|*}"
    local mpaths="${line#*|}"
    if printf '%s\n' "$mpaths" | grep -Eiq '(podman\.sock|docker\.sock|/run/user/[0-9]+/podman|/run/podman)'; then
      if [ -z "$offending" ]; then
        offending="$cname"
      else
        offending="${offending}, ${cname}"
      fi
    fi
  done <<< "$container_ids"

  if [ -n "$offending" ]; then
    fail "podman-socket" "container runtime socket mounted in running container(s): ${offending}"
  else
    pass "podman-socket" "checked ${checked} running Podman container(s); none mount podman.sock or docker.sock"
  fi
}

# 3. Check sshd password authentication and root login settings (report unknown if unreadable).
read_sshd_directive_from_files() {
  local key="$1"
  shift
  local f=""
  local val=""
  for f in "$@"; do
    val="$(awk -v target="$key" '
      /^[[:space:]]*#/ || /^[[:space:]]*$/ { next }
      {
        k = tolower($1)
        if (k == "match") { exit 0 }
        if (k == target && NF >= 2) {
          print tolower($2)
          exit 0
        }
      }
    ' "$f" 2>/dev/null || true)"
    if [ -n "$val" ]; then
      printf '%s\n' "$val"
      return 0
    fi
  done
  return 0
}

check_sshd_settings() {
  local pass_auth=""
  local root_login=""
  local kbd_auth=""
  local source_label=""
  local unreadable_dropin=0

  if command -v sshd >/dev/null 2>&1; then
    local dump=""
    dump="$(sshd -T 2>/dev/null || true)"
    if [ -n "$dump" ]; then
      source_label="sshd -T"
      pass_auth="$(printf '%s\n' "$dump" | awk '$1 == "passwordauthentication" {print tolower($2); exit}')"
      root_login="$(printf '%s\n' "$dump" | awk '$1 == "permitrootlogin" {print tolower($2); exit}')"
      kbd_auth="$(printf '%s\n' "$dump" | awk '$1 == "kbdinteractiveauthentication" {print tolower($2); exit}')"
    fi
  fi

  if [ -z "$source_label" ]; then
    if [ ! -r /etc/ssh/sshd_config ]; then
      warn "sshd" "unknown: sshd configuration not readable without elevated privileges"
      return 0
    fi
    source_label="/etc/ssh/sshd_config"
    local files=()
    if [ -d /etc/ssh/sshd_config.d ]; then
      local f=""
      for f in /etc/ssh/sshd_config.d/*.conf; do
        [ -e "$f" ] || continue
        if [ -r "$f" ]; then
          files+=("$f")
        else
          unreadable_dropin=1
        fi
      done
    fi
    files+=("/etc/ssh/sshd_config")
    pass_auth="$(read_sshd_directive_from_files "passwordauthentication" "${files[@]}")"
    root_login="$(read_sshd_directive_from_files "permitrootlogin" "${files[@]}")"
    kbd_auth="$(read_sshd_directive_from_files "kbdinteractiveauthentication" "${files[@]}")"
  fi

  case "$pass_auth" in
    no)
      pass "sshd-password" "PasswordAuthentication is no (${source_label})"
      ;;
    yes)
      fail "sshd-password" "PasswordAuthentication is yes (${source_label}); key-only auth required"
      ;;
    *)
      if [ "$unreadable_dropin" -eq 1 ]; then
        warn "sshd-password" "unknown: PasswordAuthentication not found in readable files and drop-in unreadable"
      else
        warn "sshd-password" "unknown: PasswordAuthentication not explicitly set in ${source_label}"
      fi
      ;;
  esac

  case "$root_login" in
    no)
      pass "sshd-root" "PermitRootLogin is no (${source_label})"
      ;;
    prohibit-password|without-password)
      warn "sshd-root" "PermitRootLogin is ${root_login} (${source_label}); 'no' is recommended"
      ;;
    yes|forced-commands-only)
      fail "sshd-root" "PermitRootLogin is ${root_login} (${source_label}); disable root SSH login"
      ;;
    *)
      if [ "$unreadable_dropin" -eq 1 ]; then
        warn "sshd-root" "unknown: PermitRootLogin not found in readable files and drop-in unreadable"
      else
        warn "sshd-root" "unknown: PermitRootLogin not explicitly set in ${source_label}"
      fi
      ;;
  esac

  if [ -n "$kbd_auth" ]; then
    case "$kbd_auth" in
      no)
        pass "sshd-kbd-interactive" "KbdInteractiveAuthentication is no (${source_label})"
        ;;
      yes)
        fail "sshd-kbd-interactive" "KbdInteractiveAuthentication is yes (${source_label})"
        ;;
      *)
        warn "sshd-kbd-interactive" "unknown KbdInteractiveAuthentication value (${kbd_auth})"
        ;;
    esac
  fi
}

# 4. Check host firewall status.
check_firewall() {
  local ufw_disabled=0

  if command -v ufw >/dev/null 2>&1; then
    local ufw_status=""
    ufw_status="$(ufw status 2>/dev/null || true)"
    if printf '%s\n' "$ufw_status" | grep -qi '^Status: active'; then
      pass "firewall" "ufw is active"
      return 0
    elif printf '%s\n' "$ufw_status" | grep -qi '^Status: inactive'; then
      ufw_disabled=1
    elif [ -r /etc/ufw/ufw.conf ]; then
      if grep -Eq '^[[:space:]]*ENABLED=yes' /etc/ufw/ufw.conf 2>/dev/null; then
        if command -v systemctl >/dev/null 2>&1 && systemctl is-active --quiet ufw 2>/dev/null; then
          pass "firewall" "ufw service is active and ENABLED=yes (inspect rules as root to verify policy)"
          return 0
        fi
        warn "firewall" "ufw.conf has ENABLED=yes, but live status requires elevated privileges"
        return 0
      elif grep -Eq '^[[:space:]]*ENABLED=no' /etc/ufw/ufw.conf 2>/dev/null; then
        ufw_disabled=1
      fi
    fi
  fi

  if command -v systemctl >/dev/null 2>&1 && systemctl is-active --quiet firewalld 2>/dev/null; then
    pass "firewall" "firewalld service is active"
    return 0
  fi

  if command -v nft >/dev/null 2>&1; then
    local nft_rules=""
    nft_rules="$(nft list ruleset 2>/dev/null || true)"
    if [ -n "$nft_rules" ]; then
      pass "firewall" "nftables ruleset is active"
      return 0
    fi
  fi

  if command -v systemctl >/dev/null 2>&1 && systemctl is-active --quiet nftables 2>/dev/null; then
    pass "firewall" "nftables service is active (inspect rules as root to verify policy)"
    return 0
  fi

  if [ "$ufw_disabled" -eq 1 ]; then
    fail "firewall" "ufw is inactive and neither nftables nor firewalld is active"
  else
    warn "firewall" "unknown: unable to verify host firewall status without elevated privileges"
  fi
}

# 5. Check world-readable secret/backup paths under known Backplane directories.
check_file_permissions() {
  local raw_dirs=()
  if [ -n "$BACKPLANE_AUDIT_DIRS" ]; then
    local IFS=':'
    # shellcheck disable=SC2206
    raw_dirs=($BACKPLANE_AUDIT_DIRS)
  else
    raw_dirs=(
      "/home/somhairle/backplane"
      "${HOME}/backplane"
      "${HOME}/.hermes/secrets"
      "/etc/backplane"
      "/var/lib/backplane"
    )
  fi

  local checked_dirs=()
  local found_any=0
  local had_issue=0
  local d=""

  for d in "${raw_dirs[@]}"; do
    [ -z "$d" ] && continue
    [ -d "$d" ] || continue

    local already=0
    local seen=""
    for seen in "${checked_dirs[@]+"${checked_dirs[@]}"}"; do
      if [ "$seen" = "$d" ]; then
        already=1
        break
      fi
    done
    [ "$already" -eq 1 ] && continue
    checked_dirs+=("$d")
    found_any=1

    # Check the root directory itself if it is a secrets or data/backups directory.
    local root_world=""
    root_world="$(find "$d" -maxdepth 0 \( -perm -0004 -o -perm -0002 -o -perm -0001 \) -print 2>/dev/null || true)"
    if [ -n "$root_world" ]; then
      case "$d" in
        *secrets*|*archives*|*backups*)
          fail "file-perms" "world-accessible sensitive directory: ${d} (expected 0700)"
          had_issue=1
          ;;
      esac
    fi

    # Check sensitive subdirectories (data, archives, backups, instances, secrets).
    local bad_dirs=""
    bad_dirs="$(find "$d" -maxdepth 3 -type d \( -name 'archives' -o -name 'backups' -o -name 'data' -o -name 'instances' -o -name 'secrets' \) \( -perm -0004 -o -perm -0002 -o -perm -0001 \) -print 2>/dev/null || true)"
    if [ -n "$bad_dirs" ]; then
      local p=""
      while IFS= read -r p; do
        [ -z "$p" ] && continue
        fail "file-perms" "world-accessible Backplane data/backup directory: ${p} (expected 0700)"
        had_issue=1
      done <<< "$bad_dirs"
    fi

    # Check secret and backup files for world-readable/writable/executable bits (excluding bin/).
    local bad_files=""
    bad_files="$(find "$d" -maxdepth 3 -type f ! -path '*/bin/*' \( -name 'backplane.env' -o -name 'agent.env' -o -name '*.env' -o -name 'backplane-admin-*' -o -name 'backplane-agent-*' -o -path '*/secrets/backplane-*' -o -name '*.key' -o -name '*.pem' -o -name 'backplane.db' -o -name 'backplane.db-*' -o -name '*.zip' -o -name '*.tar*' \) \( -perm -0004 -o -perm -0002 -o -perm -0001 \) -print 2>/dev/null || true)"
    if [ -n "$bad_files" ]; then
      local p=""
      while IFS= read -r p; do
        [ -z "$p" ] && continue
        fail "file-perms" "world-accessible secret/backup file: ${p} (expected 0600)"
        had_issue=1
      done <<< "$bad_files"
    fi

    # Warn on group-readable secret files (excluding bin/).
    local group_files=""
    group_files="$(find "$d" -maxdepth 3 -type f ! -path '*/bin/*' \( -name 'backplane.env' -o -name 'agent.env' -o -name '*.env' -o -name 'backplane-admin-*' -o -name 'backplane-agent-*' -o -path '*/secrets/backplane-*' -o -name '*.key' -o -name '*.pem' \) \( -perm -0040 -o -perm -0020 \) -print 2>/dev/null || true)"
    if [ -n "$group_files" ]; then
      local p=""
      while IFS= read -r p; do
        [ -z "$p" ] && continue
        warn "file-perms" "group-accessible secret file: ${p} (expected 0600)"
        had_issue=1
      done <<< "$group_files"
    fi
  done

  if [ "$found_any" -eq 0 ]; then
    warn "file-perms" "no known Backplane host directories exist on this machine (set BACKPLANE_AUDIT_DIRS for custom paths)"
  elif [ "$had_issue" -eq 0 ]; then
    pass "file-perms" "no world-readable secret or backup paths found under checked Backplane directories"
  fi
}

# 6. Check cloudflared service status (and Pangolin resolver wrapper if present).
check_cloudflared() {
  local active=0
  local mode=""

  if command -v systemctl >/dev/null 2>&1; then
    if systemctl is-active --quiet cloudflared 2>/dev/null; then
      active=1
      mode="systemd system unit"
    elif systemctl --user is-active --quiet cloudflared 2>/dev/null; then
      active=1
      mode="systemd user unit"
    fi
  fi

  if [ "$active" -eq 0 ] && command -v pgrep >/dev/null 2>&1; then
    if pgrep -x cloudflared >/dev/null 2>&1 || pgrep -x cloudflared.real >/dev/null 2>&1; then
      active=1
      mode="running process"
    fi
  fi

  if [ "$active" -eq 1 ]; then
    pass "cloudflared" "cloudflared is active (${mode})"
  elif command -v cloudflared >/dev/null 2>&1 || [ -x /home/somhairle/bin/cloudflared ]; then
    warn "cloudflared" "cloudflared binary found, but service/process is not active"
  else
    warn "cloudflared" "cloudflared is not installed or not detectable on this host"
  fi

  if [ -f /home/somhairle/bin/cloudflared ]; then
    if grep -q 'TUNNEL_DNS_RESOLVER_ADDRS' /home/somhairle/bin/cloudflared 2>/dev/null; then
      pass "cloudflared-wrapper" "/home/somhairle/bin/cloudflared preserves TUNNEL_DNS_RESOLVER_ADDRS"
    else
      warn "cloudflared-wrapper" "/home/somhairle/bin/cloudflared present without TUNNEL_DNS_RESOLVER_ADDRS"
    fi
  fi
}

# 7. Check TLS and security headers via curl if BACKPLANE_CHECK_URL is provided.
check_tls_headers() {
  if [ -z "$BACKPLANE_CHECK_URL" ]; then
    warn "tls-headers" "skipped (set BACKPLANE_CHECK_URL=https://... to verify TLS and HTTP security headers)"
    return 0
  fi

  case "$BACKPLANE_CHECK_URL" in
    https://*)
      ;;
    *)
      fail "tls-headers" "BACKPLANE_CHECK_URL must start with https://"
      return 0
      ;;
  esac

  if ! command -v curl >/dev/null 2>&1; then
    warn "tls-headers" "curl not installed; cannot check TLS headers"
    return 0
  fi

  local headers=""
  if ! headers="$(curl -sSI --max-time 10 --proto '=https' --tlsv1.2 "$BACKPLANE_CHECK_URL" 2>/dev/null)"; then
    fail "tls-headers" "HTTPS request failed (TLS >= 1.2 handshake or connectivity error)"
    return 0
  fi

  local is_access_redirect=0
  if printf '%s\n' "$headers" | grep -Eiq '^location:.*cloudflareaccess\.com'; then
    is_access_redirect=1
    pass "tls-access" "Cloudflare Access redirect detected at edge"
  fi

  if printf '%s\n' "$headers" | grep -Eiq '^strict-transport-security:[[:space:]]*.*max-age=[1-9]'; then
    pass "tls-hsts" "Strict-Transport-Security header present"
  else
    fail "tls-hsts" "Strict-Transport-Security header missing on HTTPS response"
  fi

  if printf '%s\n' "$headers" | grep -Eiq '^x-content-type-options:[[:space:]]*nosniff'; then
    pass "header-nosniff" "X-Content-Type-Options: nosniff present"
  elif [ "$is_access_redirect" -eq 1 ]; then
    warn "header-nosniff" "absent on Cloudflare Access redirect; verify origin headers on /healthz or authenticated request"
  else
    fail "header-nosniff" "X-Content-Type-Options: nosniff missing"
  fi

  if printf '%s\n' "$headers" | grep -Eiq '^x-frame-options:[[:space:]]*(deny|sameorigin)'; then
    pass "header-xfo" "X-Frame-Options present"
  elif [ "$is_access_redirect" -eq 1 ]; then
    warn "header-xfo" "absent on Cloudflare Access redirect; verify origin headers on /healthz or authenticated request"
  else
    fail "header-xfo" "X-Frame-Options missing"
  fi

  if printf '%s\n' "$headers" | grep -Eiq '^referrer-policy:'; then
    pass "header-referrer" "Referrer-Policy present"
  elif [ "$is_access_redirect" -eq 1 ]; then
    warn "header-referrer" "absent on Cloudflare Access redirect; verify origin headers on /healthz or authenticated request"
  else
    fail "header-referrer" "Referrer-Policy missing"
  fi

  if printf '%s\n' "$headers" | grep -Eiq '^content-security-policy:'; then
    pass "header-csp" "Content-Security-Policy present"
  elif [ "$is_access_redirect" -eq 1 ]; then
    warn "header-csp" "absent on Cloudflare Access redirect; verify origin headers on /healthz or authenticated request"
  else
    fail "header-csp" "Content-Security-Policy missing"
  fi
}

# 8. Scan repository for secret files and plaintext token patterns (excluding target, node_modules, .git).
check_repo_secrets() {
  if [ ! -d "$REPO_ROOT" ]; then
    warn "repo-secrets" "repository root not found: ${REPO_ROOT}"
    return 0
  fi

  local repo_issues=0

  # 8a. Check for committed/untracked .env or private key files in repo tree.
  local bad_secret_files=""
  bad_secret_files="$(find "$REPO_ROOT" \
    \( -name .git -o -name target -o -name node_modules \) -prune -o \
    -type f \( -name '.env' -o -name '.env.*' -o -name 'backplane.env' -o -name 'agent.env' -o -name '*.pem' -o -name '*.key' -o -name '*.p12' \) \
    ! -name '*.example' ! -name '*.template' -print 2>/dev/null || true)"

  if [ -n "$bad_secret_files" ]; then
    local f=""
    while IFS= read -r f; do
      [ -z "$f" ] && continue
      local rel="${f#"${REPO_ROOT}/"}"
      fail "repo-secrets" "secret/env/key file found in repository tree: ${rel}"
      repo_issues=1
    done <<< "$bad_secret_files"
  fi

  # 8b. Scan file contents for high-confidence token/key patterns (never print matched values).
  # Split markers prevent this script's own regex definitions from triggering self-matches.
  local pat_privkey="-----BEGIN (RSA |EC |DSA |OPENSSH |PGP )?PRIVATE"" KEY-----"
  local pat_tokens="(gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|AKIA[0-9A-Z]{16}|xox[baprs]-[A-Za-z0-9-]{10,}|eyJhIjoi[A-Za-z0-9+/=]{20,}|sk-(proj-|ant-)[A-Za-z0-9_-]{20,})"
  local pat_bp_assign="BACKPLANE_(ADMIN_PASSWORD|AGENT_TOKEN)[[:space:]]*=[[:space:]]*"
  local pat_placeholder="^[\"']?(replace-with|dev-only|<|\\\$|CHANGE_ME|EXAMPLE|example|your-|dummy|test|invalid|wrong-password|super-secret|agent-secret|pass|tok|\\[REDACTED\\])"

  local candidate=""
  while IFS= read -r candidate; do
    [ -z "$candidate" ] && continue
    local rel="${candidate#"${REPO_ROOT}/"}"

    if grep -Iq . "$candidate" 2>/dev/null; then
      if grep -Eq "$pat_privkey" "$candidate" 2>/dev/null; then
        fail "repo-secrets" "private key header detected in ${rel} (value suppressed)"
        repo_issues=1
      fi

      if grep -Eq "$pat_tokens" "$candidate" 2>/dev/null; then
        fail "repo-secrets" "plaintext service token pattern detected in ${rel} (value suppressed)"
        repo_issues=1
      fi

      if grep -Eq "$pat_bp_assign" "$candidate" 2>/dev/null; then
        local non_placeholder_hit=0
        local assign_line=""
        while IFS= read -r assign_line; do
          [ -z "$assign_line" ] && continue
          # Extract RHS after first '=' without printing it.
          local rhs="${assign_line#*=}"
          # Trim leading/trailing horizontal whitespace.
          rhs="${rhs#"${rhs%%[![:space:]]*}"}"
          rhs="${rhs%"${rhs##*[![:space:]]}"}"
          [ -z "$rhs" ] && continue
          if ! printf '%s\n' "$rhs" | grep -Eq "$pat_placeholder"; then
            non_placeholder_hit=1
            break
          fi
        done < <(grep -E "$pat_bp_assign" "$candidate" 2>/dev/null || true)

        if [ "$non_placeholder_hit" -eq 1 ]; then
          fail "repo-secrets" "non-placeholder BACKPLANE credential assignment in ${rel} (value suppressed)"
          repo_issues=1
        fi
      fi
    fi
  done < <(find "$REPO_ROOT" \
    \( -name .git -o -name target -o -name node_modules -o -path '*/web/build' -o -path '*/web/.svelte-kit' \) -prune -o \
    -type f -print 2>/dev/null || true)

  if [ "$repo_issues" -eq 0 ]; then
    pass "repo-secrets" "no secret files or plaintext token patterns detected in repository"
  fi
}

check_loopback_ports
check_podman_mounts
check_sshd_settings
check_firewall
check_file_permissions
check_cloudflared
check_tls_headers
check_repo_secrets

printf 'Summary: PASS=%d WARN=%d FAIL=%d\n' "$PASS_COUNT" "$WARN_COUNT" "$FAIL_COUNT"

if [ "$FAIL_COUNT" -gt 0 ]; then
  exit 1
fi
if [ "$STRICT" -eq 1 ] && [ "$WARN_COUNT" -gt 0 ]; then
  exit 1
fi
exit 0
