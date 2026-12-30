#!/usr/bin/env bash
set -euo pipefail

# Backplane desktop runtime entrypoint (profile=desktop).
# Starts an isolated in-container virtual desktop stack (D-Bus session, Xvfb :99
# with XTEST/RANDR, openbox, AT-SPI bus, and optional loopback-only noVNC) without
# using any host X11 socket, then execs `hermes gateway run`.

DISPLAY="${DISPLAY:-:99}"
DESKTOP_SCREEN="${DESKTOP_SCREEN:-1440x900x24}"
NO_AT_BRIDGE="${NO_AT_BRIDGE:-0}"
BACKPLANE_PROFILE="${BACKPLANE_PROFILE:-desktop}"
ENABLE_NOVNC="${ENABLE_NOVNC:-0}"
NOVNC_PORT="${NOVNC_PORT:-6080}"
VNC_PORT="${VNC_PORT:-5900}"
RUNTIME_ENV_FILE="/tmp/backplane-desktop.env"

# Enforce an isolated container-local virtual display (never host :0 or remote TCP X11).
if [[ ! "${DISPLAY}" =~ ^:([1-9][0-9]*)$ ]]; then
    echo "ERROR: DISPLAY must be a container-local virtual display such as :99 (got '${DISPLAY}')." >&2
    exit 1
fi
DISPLAY_NUM="${BASH_REMATCH[1]}"

# Do not inherit host Xauthority state.
unset XAUTHORITY
export DISPLAY NO_AT_BRIDGE BACKPLANE_PROFILE

# Seed the pinned cua-driver into the persistent Hermes data directory because
# runtime bind mounts hide /opt/data baked during image build.
if [ -d /opt/hermes-cua-tools ] && [ -w /opt/data ]; then
    mkdir -p /opt/data/tools
    if [ ! -f /opt/data/tools/facts.json ]; then
        cp -a /opt/hermes-cua-tools/. /opt/data/tools/ || true
    fi
fi

declare -a PIDS=()
CLEANUP_DONE=0

cleanup() {
    local exit_code=$?
    if [ "${CLEANUP_DONE}" = "1" ]; then
        return "${exit_code}"
    fi
    CLEANUP_DONE=1

    # Terminate tracked desktop helpers in reverse startup order.
    local idx pid
    for (( idx=${#PIDS[@]}-1; idx>=0; idx-- )); do
        pid="${PIDS[idx]}"
        if kill -0 "${pid}" 2>/dev/null; then
            kill -TERM "${pid}" 2>/dev/null || true
        fi
    done
    for (( idx=${#PIDS[@]}-1; idx>=0; idx-- )); do
        pid="${PIDS[idx]}"
        wait "${pid}" 2>/dev/null || true
    done

    rm -f "${RUNTIME_ENV_FILE}" \
        "/tmp/.X${DISPLAY_NUM}-lock" \
        "/tmp/.X11-unix/X${DISPLAY_NUM}"
    return "${exit_code}"
}

trap cleanup EXIT INT TERM

# Prepare private runtime directory for D-Bus and desktop tools.
XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/tmp/runtime-$(id -u)}"
mkdir -p "${XDG_RUNTIME_DIR}"
chmod 0755 "${XDG_RUNTIME_DIR}"
if id -u hermes >/dev/null 2>&1; then chown hermes:hermes "${XDG_RUNTIME_DIR}" 2>/dev/null || true; fi
export XDG_RUNTIME_DIR

# 1. Start an isolated D-Bus session bus.
DBUS_SOCKET="${XDG_RUNTIME_DIR}/bus"
rm -f "${DBUS_SOCKET}"
if command -v dbus-daemon >/dev/null 2>&1; then
    dbus-daemon --session \
        --address="unix:path=${DBUS_SOCKET}" \
        --nofork \
        --nopidfile &
    DBUS_PID=$!
    PIDS+=("${DBUS_PID}")
    export DBUS_SESSION_BUS_ADDRESS="unix:path=${DBUS_SOCKET}"

    dbus_ready=0
    for _ in $(seq 1 50); do
        if [ -S "${DBUS_SOCKET}" ]; then
            dbus_ready=1
            break
        fi
        if ! kill -0 "${DBUS_PID}" 2>/dev/null; then
            echo "ERROR: dbus-daemon exited unexpectedly during startup." >&2
            exit 1
        fi
        sleep 0.1
    done
    if [ "${dbus_ready}" != "1" ]; then
        echo "ERROR: Timed out waiting for D-Bus session socket ${DBUS_SOCKET}." >&2
        exit 1
    fi
elif command -v dbus-launch >/dev/null 2>&1; then
    eval "$(dbus-launch --sh-syntax)"
    if [ -n "${DBUS_SESSION_BUS_PID:-}" ]; then
        PIDS+=("${DBUS_SESSION_BUS_PID}")
    fi
else
    echo "ERROR: Neither dbus-daemon nor dbus-launch is installed." >&2
    exit 1
fi

# 2. Start Xvfb on :99 (1440x900x24) with XTEST and RANDR; never listen on TCP.
mkdir -p /tmp/.X11-unix
chmod 1777 /tmp/.X11-unix
rm -f "/tmp/.X${DISPLAY_NUM}-lock" "/tmp/.X11-unix/X${DISPLAY_NUM}"

Xvfb "${DISPLAY}" \
    -screen 0 "${DESKTOP_SCREEN}" \
    -ac \
    +extension XTEST \
    +extension RANDR \
    +render \
    -noreset \
    -nolisten tcp &
XVFB_PID=$!
PIDS+=("${XVFB_PID}")

xvfb_ready=0
for _ in $(seq 1 50); do
    if xdpyinfo -display "${DISPLAY}" >/dev/null 2>&1; then
        xvfb_ready=1
        break
    fi
    if ! kill -0 "${XVFB_PID}" 2>/dev/null; then
        echo "ERROR: Xvfb exited unexpectedly during startup." >&2
        exit 1
    fi
    sleep 0.1
done
if [ "${xvfb_ready}" != "1" ]; then
    echo "ERROR: Timed out waiting for Xvfb on ${DISPLAY}." >&2
    exit 1
fi

# 3. Start Openbox window manager on the virtual display.
openbox --sm-disable &
OPENBOX_PID=$!
PIDS+=("${OPENBOX_PID}")
sleep 0.2
if ! kill -0 "${OPENBOX_PID}" 2>/dev/null; then
    echo "ERROR: openbox exited unexpectedly during startup." >&2
    exit 1
fi

# 4. Start the AT-SPI accessibility bus so pyatspi / computer-use tools can inspect UI trees.
ATSPI_LAUNCHER=""
for candidate in \
    /usr/libexec/at-spi-bus-launcher \
    /usr/lib/at-spi2-core/at-spi-bus-launcher; do
    if [ -x "${candidate}" ]; then
        ATSPI_LAUNCHER="${candidate}"
        break
    fi
done
if [ -n "${ATSPI_LAUNCHER}" ]; then
    "${ATSPI_LAUNCHER}" --launch-immediately &
    ATSPI_PID=$!
    PIDS+=("${ATSPI_PID}")
else
    echo "WARNING: at-spi-bus-launcher not found; AT-SPI accessibility bus was not started." >&2
fi

# Allow the Hermes runtime user (non-root) to reach the session bus and AT-SPI sockets.
chmod 0755 "${XDG_RUNTIME_DIR}" "${XDG_RUNTIME_DIR}/at-spi" "${XDG_RUNTIME_DIR}/dbus-1" "${XDG_RUNTIME_DIR}/dconf" 2>/dev/null || true
find "${XDG_RUNTIME_DIR}" -maxdepth 2 -type s -exec chmod 0777 {} + 2>/dev/null || true

# Persist session environment for container healthchecks (`healthcheck.sh`).
(
    umask 022
    cat > "${RUNTIME_ENV_FILE}" <<EOF
export DISPLAY='${DISPLAY}'
export NO_AT_BRIDGE='${NO_AT_BRIDGE}'
export XDG_RUNTIME_DIR='${XDG_RUNTIME_DIR}'
export DBUS_SESSION_BUS_ADDRESS='${DBUS_SESSION_BUS_ADDRESS}'
EOF
)

# 5. Optional noVNC bridge, strictly bound to 127.0.0.1:6080 (disabled by default).
if [ "${ENABLE_NOVNC}" = "1" ] || [ "${ENABLE_NOVNC}" = "true" ]; then
    if ! command -v websockify >/dev/null 2>&1 || [ ! -d /usr/share/novnc ]; then
        echo "ERROR: ENABLE_NOVNC=1 requested, but novnc/websockify are not installed (rebuild with --build-arg INSTALL_NOVNC=1)." >&2
        exit 1
    fi

    if command -v x11vnc >/dev/null 2>&1; then
        vnc_args=(
            -display "${DISPLAY}"
            -listen 127.0.0.1
            -rfbport "${VNC_PORT}"
            -forever
            -shared
            -quiet
        )
        if [ -n "${VNC_PASSWORD_FILE:-}" ] && [ -r "${VNC_PASSWORD_FILE}" ]; then
            vnc_args+=(-rfbauth "${VNC_PASSWORD_FILE}")
        else
            vnc_args+=(-nopw)
        fi
        x11vnc "${vnc_args[@]}" &
        VNC_PID=$!
        PIDS+=("${VNC_PID}")
    elif command -v x0vncserver >/dev/null 2>&1; then
        vnc_args=(
            -display "${DISPLAY}"
            -localhost
            -rfbport "${VNC_PORT}"
        )
        if [ -n "${VNC_PASSWORD_FILE:-}" ] && [ -r "${VNC_PASSWORD_FILE}" ]; then
            vnc_args+=(-PasswordFile "${VNC_PASSWORD_FILE}")
        else
            vnc_args+=(-SecurityTypes None)
        fi
        x0vncserver "${vnc_args[@]}" &
        VNC_PID=$!
        PIDS+=("${VNC_PID}")
    else
        echo "ERROR: ENABLE_NOVNC=1 requested, but neither x11vnc nor x0vncserver is installed." >&2
        exit 1
    fi

    websockify --web=/usr/share/novnc "127.0.0.1:${NOVNC_PORT}" "127.0.0.1:${VNC_PORT}" &
    NOVNC_PID=$!
    PIDS+=("${NOVNC_PID}")
fi

# 6. Exec the Hermes gateway process.
# Handles both direct invocation (no args) and Backplane's explicit container Cmd
# (`["gateway", "run"]`). On successful exec, Hermes becomes PID 1 and handles
# SIGTERM directly; if bootstrap or exec fails, the trap above cleans up helpers.
if [ "$#" -eq 0 ]; then
    set -- hermes gateway run
elif [ "$1" = "gateway" ] || [ "$1" = "computer-use" ]; then
    set -- hermes "$@"
fi

# A freshly-created instance's data directory is created by the node agent;
# inside rootless Podman it may not be owned by the Hermes runtime user. Make
# sure the CLI/gateway can write config.yaml, .env, auth files and database.
if id -u hermes >/dev/null 2>&1; then
    chown -R hermes:hermes "${HERMES_HOME:-/opt/data}" 2>/dev/null || true
fi

exec "$@"
