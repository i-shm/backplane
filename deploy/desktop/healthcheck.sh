#!/usr/bin/env bash
set -euo pipefail

# Container healthcheck for Backplane desktop runtime instances (profile=desktop).
# Loads the active D-Bus/X11 session environment written by entrypoint.sh and runs
# `hermes computer-use doctor`.

RUNTIME_ENV_FILE="/tmp/backplane-desktop.env"
if [ -r "${RUNTIME_ENV_FILE}" ]; then
    # shellcheck disable=SC1090
    . "${RUNTIME_ENV_FILE}"
fi

export DISPLAY="${DISPLAY:-:99}"
export NO_AT_BRIDGE="${NO_AT_BRIDGE:-0}"

exec hermes computer-use doctor
