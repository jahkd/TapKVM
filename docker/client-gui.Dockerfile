# syntax=docker/dockerfile:1.7
# Desktop GUI client in a container (X11/Wayland passthrough, see
# compose.client-gui.yml and docs/DOCKER.md). Mostly for testing; on a real
# desktop just run the native binary.
FROM rust:1.100.1-bookworm AS build
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      pkg-config clang cmake libasound2-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev \
      libxkbcommon-dev libwayland-dev libgl1-mesa-dev libegl1-mesa-dev \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/src/target-docker-gui \
    CARGO_TARGET_DIR=/src/target-docker-gui cargo build --release --locked -p tapkvm-client \
 && cp /src/target-docker-gui/release/tapkvm-client /usr/local/bin/

FROM debian:bookworm-slim
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      libasound2 libx11-6 libx11-xcb1 libxcursor1 libxrandr2 libxi6 libxkbcommon0 libxkbcommon-x11-0 \
      libwayland-client0 libwayland-egl1 libgl1 libegl1 libgl1-mesa-dri ca-certificates \
 && rm -rf /var/lib/apt/lists/*
COPY --from=build /usr/local/bin/tapkvm-client /usr/local/bin/
ENTRYPOINT ["tapkvm-client"]
