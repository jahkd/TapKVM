# TapKVM in Docker

Everything runs in containers for development, demos and tests (DECISIONS.md D36). Each component has its own compose file.

| File | Runs | Typical use |
|---|---|---|
| `docker/compose.server.yml` | `server` (streaming, test pattern) + `netd` (root helper) | Try the GUI/API, point clients at it |
| `docker/compose.client-cli.yml` | Stream test client(s) (`tapkvm-test-client`) | Load tests, recordings, CI |
| `docker/compose.client-gui.yml` | Desktop GUI client on your X11 display | Try the GUI client without installing |
| `docker/compose.test.yml` | server + netd + tester | Full end-to-end test (docs/TESTING.md) |

**Images:**
- `tapkvm:dev` (`docker/tapkvm.Dockerfile`): server + `tapkvm-test-client` (the tests' stream client, never released, D144) + GStreamer/SSH/tools for the server.
- `tapkvm-client-gui:dev` (`docker/client-gui.Dockerfile`).
- `tapkvm-dev:1.100.1` (build/test toolchain).
- `tapkvm-cross:1.100.1-5` (cross builds, and a check that macOS compiles).
- `tapkvm-rpm:el9` (`docker/rpm.Dockerfile`): Rocky Linux 9 with rpmbuild, for `scripts/package.sh rpm` (D91).

The images with Rust are pinned to Rust 1.100.1. The Debian-based images are pinned to bookworm.

## Server

```bash
docker compose -f docker/compose.server.yml up --build -d
docker compose -f docker/compose.server.yml exec server cat /var/lib/tapkvm/admin-credentials.txt
open https://localhost:8443                       # accept the self-signed certificate
docker compose -f docker/compose.server.yml exec server tapkvm-server admin status
docker compose -f docker/compose.server.yml exec server tapkvm-server admin user add viewer1
docker compose -f docker/compose.server.yml down          # add -v to delete data
```
- **Ports:** `TAPKVM_HTTPS_PORT` (default 8443) and `TAPKVM_HTTP_PORT` (8080).
- **Config:** `docker/config.docker.toml`, with `video.backend = "test"` and `network.manage_wifi = false`.
- **Fault injection:** add `--simulate-*` flags to the server `command`. These flags are only in builds with the `dev-tools` feature (D142). The test image (`compose.test.yml`, tag `tapkvm:e2e`) has them. The server image (`compose.server.yml`) is a production build and refuses them.

**What differs from a Pi:**
- No capture hardware: a moving test pattern and a test tone are used instead.
- No Wi-Fi / NetworkManager, so the Wi-Fi pages report the helper as unmanaged.
- Root-helper actions (SSH keys, Linux users, files, backup) act **inside the netd container**.
- Server self-update and restore need systemd, so you cannot test them here. Test them on a device (updates run as a systemd job, `scripts/update-apply.sh`).

## Test clients (load tests)

```bash
TAPKVM_SERVER=host.docker.internal:8443 TAPKVM_USER=viewer1 TAPKVM_PASSWORD='…' \
  docker compose -f docker/compose.client-cli.yml up --build --scale client=3
```
- Each container runs `tapkvm-test-client` (built with `cargo build -p tapkvm-client --features test-tools --bin tapkvm-test-client`, not the TapKVM app). It signs in (trusting on first use, or set `TAPKVM_FINGERPRINT`), records `TAPKVM_DURATION` seconds, and prints a JSON summary: frames, keyframes, input/audio state changes, disconnects.
- You can use `TAPKVM_PAIR_CODE` instead of a user and password.

## GUI client

```bash
xhost +si:localuser:root
docker compose -f docker/compose.client-gui.yml up --build
xhost -si:localuser:root
```
- It uses the host network (so mDNS discovery works), your X11 socket and `/dev/dri`.
- Saved servers persist in the `gui-config` volume.
- On a real desktop, the native binary is simpler: `cargo build --release -p tapkvm-client`.

## End-to-end tests

```bash
docker compose -f docker/compose.test.yml up --build --abort-on-container-exit --exit-code-from tester
docker compose -f docker/compose.test.yml down -v
```

## Cross builds / dev shell

```bash
scripts/build-all.sh              # tapkvm-cross image: Linux servers, Linux and Windows clients → dist/prod/bin/
scripts/dev.sh cargo test --workspace
scripts/dev.sh bash
```
