# shellcheck shell=bash
# One place that maps a machine's architecture (`uname -m`) to the Rust target
# TapKVM is built for. Sourced by the installer and the deploy script.
# Adding an architecture: a line here, the target in scripts/build-all.sh and
# docker/cross.Dockerfile, and a row in docs/HARDWARE.md.
tapkvm_target_for() { # tapkvm_target_for ARCH -> prints the target, fails if unknown
  case "$1" in
    armv6l)  echo "TapKVM has no version for this processor: ARMv6 (Raspberry Pi Zero W, Pi 1). Use a Zero 2 W, a Pi 3 or newer." >&2; return 1 ;;   # D194
    # armv8l: a 32-bit system on a 64-bit ARM CPU (some Armbian builds, armhf containers) (D134).
    armv7l|armv8l) echo armv7-unknown-linux-musleabihf ;;
    aarch64) echo aarch64-unknown-linux-musl ;;
    riscv64) echo riscv64gc-unknown-linux-musl ;;
    x86_64)  echo x86_64-unknown-linux-musl ;;
    *) return 1 ;;
  esac
}
