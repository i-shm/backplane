# Backplane Desktop Runtime Image Prototype (`profile=desktop`)

This directory contains a **prototype** container image definition for running Hermes Agent with an isolated in-container X11/AT-SPI virtual desktop for computer-use workloads.

> **Prototype status:** This image has **not** been built or runtime-tested yet, and `cua-driver` availability inside `docker.io/nousresearch/hermes-agent:v1.1.2-desktop` has **not** been verified. Follow the validation steps below before deploying to production nodes.

## Files

- [Dockerfile](Dockerfile) — builds on `ARG HERMES_IMAGE=docker.io/nousresearch/hermes-agent:v1.1.2-desktop`, adds Xvfb, Openbox, D-Bus, AT-SPI (`pyatspi` + GI bindings), X11 input/clipboard/display utilities, Noto CJK fonts, optional noVNC/websockify/x11vnc (`INSTALL_NOVNC=1`), and best-effort `hermes computer-use install`. Chromium is already provided by the base `-desktop` image.
- [entrypoint.sh](entrypoint.sh) — starts a container-local D-Bus session, `Xvfb :99` (`1440x900x24` with `XTEST` and `RANDR`, `-nolisten tcp`), `openbox`, the AT-SPI bus, and optional loopback-only noVNC (`127.0.0.1:6080`), then `exec`s `hermes gateway run`. Uses `trap` cleanup for bootstrap failures and signals.
- [healthcheck.sh](healthcheck.sh) — loads the container's runtime desktop session environment and executes `hermes computer-use doctor`.
- [desktop.env.example](desktop.env.example) — example runtime environment variables.

## Profile contract (`profile=desktop`)

Instances using this runtime adhere to the `profile=desktop` contract:

- **Image label:** `backplane.profile=desktop`
- **Container command:** compatible with Backplane's default `HERMES_GATEWAY_CMD` (`["gateway", "run"]`) as well as direct `hermes gateway run` invocation.
- **Gateway port:** container listens on `9120/tcp`, bound by Backplane on `127.0.0.1:<host_port>:9120/tcp`.
- **Healthcheck:** `/usr/local/bin/healthcheck.sh`, which runs `hermes computer-use doctor` against the container's live `DISPLAY` and D-Bus session.
- **Isolation:** one container equals one tenant and one virtual desktop; no host X11 socket or shared display is used.

## Environment variables

| Variable | Default | Purpose |
| --- | --- | --- |
| `BACKPLANE_PROFILE` | `desktop` | Marks the container runtime profile |
| `DISPLAY` | `:99` | Container-local virtual X11 display (must match `^:[1-9][0-9]*$`; `:0` and remote displays are rejected) |
| `NO_AT_BRIDGE` | `0` | Keeps AT-SPI accessibility bridge enabled for UI tree inspection |
| `DESKTOP_SCREEN` | `1440x900x24` | Virtual framebuffer geometry and depth (`WxHxD`) passed to `Xvfb` |
| `ENABLE_NOVNC` | `0` | Optional debug flag; set to `1` only when built with `--build-arg INSTALL_NOVNC=1` |
| `NOVNC_PORT` | `6080` | Loopback-only noVNC port (`127.0.0.1:6080`) when `ENABLE_NOVNC=1` |
| `VNC_PASSWORD_FILE` | *(unset)* | Optional path to a VNC password file inside the container when `ENABLE_NOVNC=1` |

## Resource recommendations

Configure at least the following container limits per `profile=desktop` instance:

| Resource | Recommended | Backplane `POST /api/v1/instances` field | Podman flag |
| --- | --- | --- | --- |
| Memory | **6 GiB** | `memory_bytes: 6442450944` | `--memory 6g` |
| CPU | **2 vCPU** | `cpus: 2` | `--cpus 2` |
| `/dev/shm` | **1 GiB** | `shm_bytes: 1073741824` | `--shm-size 1g` |

A 1 GiB `/dev/shm` allocation is important for Chromium renderer stability and X11 shared-memory operations; Podman's default 64 MiB `/dev/shm` frequently causes browser tab crashes.

## Build and tag naming

Use the tag convention `hermes-agent-desktop:<hermes-version>` matching the upstream Hermes tag:

```bash
# Default build (minimal desktop runtime, no noVNC)
podman build \
  --build-arg HERMES_IMAGE=docker.io/nousresearch/hermes-agent:v1.1.2-desktop \
  -t hermes-agent-desktop:v1.1.2 \
  deploy/desktop

# Optional build including noVNC/websockify/x11vnc for local debugging
podman build \
  --build-arg HERMES_IMAGE=docker.io/nousresearch/hermes-agent:v1.1.2-desktop \
  --build-arg INSTALL_NOVNC=1 \
  -t hermes-agent-desktop:v1.1.2-novnc \
  deploy/desktop
```

If you prefer TigerVNC over `x11vnc`, substitute `tigervnc-scraping-server` (`x0vncserver`, already detected by `entrypoint.sh`) or `tigervnc-standalone-server` (`Xvnc` replacing `Xvfb`) in the optional `INSTALL_NOVNC` block of [Dockerfile](Dockerfile).

## Security boundaries

- **No host X11 socket:** never bind-mount `/tmp/.X11-unix` or pass host `DISPLAY` / `XAUTHORITY` into the container. `entrypoint.sh` unsets `XAUTHORITY`, rejects `:0` and remote `DISPLAY` values, and launches `Xvfb` with `-nolisten tcp`.
- **noVNC is localhost-only and opt-in:** omitted from the default image (`INSTALL_NOVNC=0`) and disabled at runtime (`ENABLE_NOVNC=0`). When enabled, both the VNC server (`127.0.0.1:5900`) and `websockify`/noVNC (`127.0.0.1:6080`) bind strictly to loopback inside the container. If you publish port `6080` for temporary troubleshooting, bind it only on host loopback (`-p 127.0.0.1:6080:6080`), access it over an SSH port forward, and never expose noVNC through Cloudflare Tunnel or a public interface.
- **Rootless container isolation:** run under rootless Podman without `--privileged` or `--network host`, with one container and one data volume per Hermes instance.

## Validation steps

Run these checks on a Linux host with rootless Podman after building the image:

1. **Inspect base image user and build output:**
   ```bash
   podman image inspect --format '{{.Config.User}}' docker.io/nousresearch/hermes-agent:v1.1.2-desktop
   ```
   Check the build log for any `WARNING: 'hermes computer-use install'` message.

2. **Start a disposable test container with recommended resources:**
   ```bash
   podman run -d --name hermes-desktop-test \
     --memory 6g --cpus 2 --shm-size 1g \
     -p 127.0.0.1:19120:9120 \
     -e DISPLAY=:99 \
     -e NO_AT_BRIDGE=0 \
     hermes-agent-desktop:v1.1.2
   ```

3. **Run the healthcheck and computer-use diagnostics:**
   ```bash
   podman exec hermes-desktop-test /usr/local/bin/healthcheck.sh
   podman healthcheck run hermes-desktop-test
   ```

4. **Verify Xvfb extensions, window manager, AT-SPI, CJK fonts, and gateway:**
   ```bash
   # Verify XTEST and RANDR on :99
   podman exec hermes-desktop-test xdpyinfo -display :99 | grep -E 'dimensions:|XTEST|RANDR'

   # Verify Openbox and AT-SPI Python bindings
   podman exec hermes-desktop-test bash -c '. /tmp/backplane-desktop.env && python3 -c "import pyatspi; print(pyatspi.Registry.getDesktopCount())"'

   # Verify Noto CJK fonts
   podman exec hermes-desktop-test fc-list :lang=zh | head -n 5

   # Verify Hermes gateway responds on loopback
   curl -fsS -o /dev/null -w '%{http_code}\n' http://127.0.0.1:19120/
   ```

5. **Optional noVNC check (only for images built with `INSTALL_NOVNC=1`):**
   ```bash
   podman run -d --name hermes-desktop-novnc-test \
     --memory 6g --cpus 2 --shm-size 1g \
     -p 127.0.0.1:19121:9120 \
     -p 127.0.0.1:6080:6080 \
     -e ENABLE_NOVNC=1 \
     hermes-agent-desktop:v1.1.2-novnc

   curl -fsS -o /dev/null -w '%{http_code}\n' http://127.0.0.1:6080/vnc.html
   ```

6. **Clean up disposable containers:**
   ```bash
   podman rm -f hermes-desktop-test hermes-desktop-novnc-test
   ```

## Known limitations

- **Unbuilt prototype:** neither the image build nor runtime startup has been executed yet; treat this as a baseline prototype until validated on a target Linux node.
- **`cua-driver` availability must be verified:** `Dockerfile` runs `hermes computer-use install` on a best-effort basis. Depending on what `docker.io/nousresearch/hermes-agent:v1.1.2-desktop` ships (and whether outbound network access is available at build time), `cua-driver` may require additional dependencies, a separate installation step, or runtime verification via `hermes computer-use doctor`.
- **noVNC is optional:** noVNC is excluded by default (`INSTALL_NOVNC=0`, `ENABLE_NOVNC=0`) to minimize image size and attack surface.
- **Runtime user verification:** `Dockerfile` switches to `USER root` for `apt-get` and script installation; confirm whether the base image expects a non-root `USER` once inspected.
- **File permissions in Git:** `Dockerfile` explicitly runs `chmod 0755` on `entrypoint.sh` and `healthcheck.sh` during image build so container permissions do not rely on host checkout modes.
