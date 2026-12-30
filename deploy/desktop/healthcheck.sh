#!/usr/bin/env bash
set -euo pipefail

# Lightweight container liveness check for Backplane desktop instances.
# Desktop/Computer-Use readiness is diagnosed separately; this check must not
# spawn cua-driver/MCP health probes every 30 seconds or treat a degraded
# computer-use doctor report as the container being dead.

RUNTIME_ENV_FILE="/tmp/backplane-desktop.env"
if [ -r "${RUNTIME_ENV_FILE}" ]; then
    # shellcheck disable=SC1090
    . "${RUNTIME_ENV_FILE}"
fi

# Hermes webapp responds on 127.0.0.1:9120 once the gateway is serving; 2xx/3xx
# are success, 5xx is failure.
code="$(curl -sS -o /dev/null -w '%{http_code}' --max-time 5 http://127.0.0.1:9120/ || true)"
case "${code}" in
    2??|3??|401|403) ;;
    *) echo "Hermes webapp unhealthy (HTTP ${code:-none})"; exit 1 ;;
esac

# For the desktop profile, make sure the virtual display process is alive.
if [ "${BACKPLANE_PROFILE:-}" = "desktop" ] && ! pgrep -x Xvfb >/dev/null 2>&1; then
    echo "Xvfb is not running"
    exit 1
fi

exit 0
