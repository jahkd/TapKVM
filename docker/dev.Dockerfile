# TapKVM development / build / test image.
#
# Pinned toolchain (see rust-toolchain.toml and docs/DECISIONS.md D35) plus
# everything needed to build and test all crates on Linux x86_64/arm64:
#   - GStreamer tools + plugins (server pipelines, test pattern, hardware-less tests)
#   - ALSA / X11 / Wayland / GL headers (desktop client: cpal + eframe)
#   - v4l-utils, openssh-client (ssh-keygen for netd tests), tar, curl
#
# Build:  docker build -f docker/dev.Dockerfile -t tapkvm-dev:1.100.1 .
# Use:    scripts/dev.sh cargo test --workspace
FROM rust:1.100.1-bookworm

RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      gstreamer1.0-tools gstreamer1.0-plugins-base gstreamer1.0-plugins-good \
      gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly gstreamer1.0-libav \
      v4l-utils alsa-utils openssh-client openssh-server iw tar curl jq \
      pkg-config libasound2-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev \
      libxkbcommon-dev libwayland-dev libgl1-mesa-dev libegl1-mesa-dev \
      clang cmake file \
    && rm -rf /var/lib/apt/lists/*

RUN rustup component add rustfmt clippy

# scripts/dev.sh mounts the cache folder at /cache (D105).
ENV CARGO_TARGET_DIR=/cache/target-docker
WORKDIR /work
