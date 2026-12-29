# Backplane desktop runtime image prototype (profile=desktop).
#
# Build (default, no noVNC):
#   podman build -t hermes-agent-desktop:v1.1.2 deploy/desktop
#
# Build with optional localhost-only noVNC debugging stack:
#   podman build --build-arg INSTALL_NOVNC=1 -t hermes-agent-desktop:v1.1.2 deploy/desktop

ARG HERMES_IMAGE=docker.io/nousresearch/hermes-agent:v1.1.2-desktop
FROM ${HERMES_IMAGE}

ARG HERMES_IMAGE
# Set INSTALL_NOVNC=1 to include optional noVNC + websockify + x11vnc
# (bound strictly to 127.0.0.1 at runtime and disabled unless ENABLE_NOVNC=1).
# Alternative VNC backends if preferred: tigervnc-scraping-server (x0vncserver)
# or tigervnc-standalone-server (Xvnc replacing Xvfb).
ARG INSTALL_NOVNC=0
# Best-effort installation of cua-driver via `hermes computer-use install`.
# Set INSTALL_CUA_DRIVER=0 to skip during image build.
ARG INSTALL_CUA_DRIVER=1

# Ensure root privileges for Debian package installation and /usr/local/bin setup.
# Verify base image Config.User (`podman image inspect --format '{{.Config.User}}'`)
# on first build if a non-root runtime user should be restored.
USER root

ENV DEBIAN_FRONTEND=noninteractive

# Chromium is already provided by the `-desktop` base image; do not reinstall it here.
RUN set -eux; \
    apt-get update; \
    apt-get install -y --no-install-recommends \
        xvfb \
        openbox \
        dbus-x11 \
        at-spi2-core \
        python3-pyatspi \
        gir1.2-atspi-2.0 \
        xclip \
        xdotool \
        x11-utils \
        x11-xserver-utils \
        fonts-noto-cjk; \
    if [ "${INSTALL_NOVNC}" = "1" ]; then \
        apt-get install -y --no-install-recommends \
            novnc \
            websockify \
            x11vnc; \
    fi; \
    if command -v fc-cache >/dev/null 2>&1; then \
        fc-cache -f; \
    fi; \
    apt-get clean; \
    rm -rf /var/lib/apt/lists/* /tmp/* /var/tmp/*

# Best-effort cua-driver installation. Availability inside the base image has not
# been verified yet; validate with `hermes computer-use doctor` after building.
RUN set -eux; \
    if [ "${INSTALL_CUA_DRIVER}" = "1" ]; then \
        if command -v hermes >/dev/null 2>&1; then \
            hermes computer-use install || \
                echo "WARNING: 'hermes computer-use install' failed or is unavailable in base image; verify cua-driver with 'hermes computer-use doctor'." >&2; \
            mkdir -p /opt/hermes-cua-tools; \
            cp -a /opt/data/tools/. /opt/hermes-cua-tools/ 2>/dev/null || true; \
            find /opt/hermes-cua-tools -maxdepth 2 -type f -name cua-driver -exec ln -sf {} /usr/local/bin/cua-driver \; ; \
        else \
            echo "WARNING: 'hermes' binary not found on PATH during build; skipping 'hermes computer-use install'." >&2; \
        fi; \
    fi

COPY entrypoint.sh /usr/local/bin/entrypoint.sh
COPY healthcheck.sh /usr/local/bin/healthcheck.sh
RUN chmod 0755 /usr/local/bin/entrypoint.sh /usr/local/bin/healthcheck.sh

ENV BACKPLANE_PROFILE=desktop \
    DISPLAY=:99 \
    NO_AT_BRIDGE=0 \
    DESKTOP_SCREEN=1440x900x24 \
    ENABLE_NOVNC=0 \
    NOVNC_PORT=6080

LABEL org.opencontainers.image.title="hermes-agent-desktop" \
      org.opencontainers.image.description="Hermes Agent desktop runtime image prototype for Backplane (profile=desktop)" \
      backplane.profile="desktop" \
      backplane.base-image="${HERMES_IMAGE}"

# Expose only the Hermes gateway port; optional noVNC stays loopback-only on 127.0.0.1:6080.
EXPOSE 9120

HEALTHCHECK --interval=30s --timeout=10s --start-period=20s --retries=3 \
    CMD ["/usr/local/bin/healthcheck.sh"]

ENTRYPOINT ["/usr/local/bin/entrypoint.sh"]
CMD ["gateway", "run"]
