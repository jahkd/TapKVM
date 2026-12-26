# syntax=docker/dockerfile:1.7
# TapKVM runtime image: tapkvm-server (serve + netd + admin CLI) and
# tapkvm-test-client (the tests' stream client, never released: D144), plus the
# GStreamer/V4L2/SSH tools they call.
# Used by compose.server.yml, compose.client-cli.yml and compose.test.yml.
# See docs/DOCKER.md.
#
#   docker build -f docker/tapkvm.Dockerfile -t tapkvm:dev .

# ---------------------------------------------------------------- build stage
FROM rust:1.100.1-bookworm AS build
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      pkg-config clang cmake && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
# Extra tapkvm-server features: compose.test.yml builds with dev-tools (the
# fault injection the end-to-end test uses, D142); the default is a production build.
ARG SERVER_FEATURES=""
# The GitHub repository the box updates from (D138). Empty: packaging/project.env's;
# "none": no repository, so the box never asks GitHub (compose.test.yml: tests
# never reach the network).
ARG UPDATE_REPO=""
# Cache the crate registry and the target dir between builds.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/src/target-docker \
    if [ "$UPDATE_REPO" = none ]; then export TAPKVM_REPO=; elif [ -n "$UPDATE_REPO" ]; then export TAPKVM_REPO="$UPDATE_REPO"; fi \
 && CARGO_TARGET_DIR=/src/target-docker cargo build --release --locked -p tapkvm-server ${SERVER_FEATURES:+--features "$SERVER_FEATURES"} \
 && CARGO_TARGET_DIR=/src/target-docker cargo build --release --locked -p tapkvm-client --no-default-features --features test-tools --bin tapkvm-test-client \
 && cp /src/target-docker/release/tapkvm-server /src/target-docker/release/tapkvm-test-client /usr/local/bin/

# -------------------------------------------------------------- runtime stage
FROM debian:bookworm-slim AS runtime
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      gstreamer1.0-tools gstreamer1.0-plugins-base gstreamer1.0-plugins-good \
      gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly gstreamer1.0-libav \
      v4l-utils openssh-server openssh-client tar gzip ca-certificates curl jq sudo \
      iproute2 procps passwd file oathtool \
 && rm -rf /var/lib/apt/lists/* \
 && mkdir -p /run/sshd /etc/tapkvm /var/lib/tapkvm
COPY --from=build /usr/local/bin/tapkvm-server /usr/local/bin/tapkvm-test-client /usr/local/bin/
COPY --chmod=0644 docker/config.docker.toml /etc/tapkvm/config.toml
COPY docker/entrypoint.sh /usr/local/bin/tapkvm-entrypoint
COPY docker/client-entrypoint.sh /usr/local/bin/tapkvm-client-entrypoint
RUN chmod +x /usr/local/bin/tapkvm-entrypoint /usr/local/bin/tapkvm-client-entrypoint
ENV TAPKVM_RUNTIME_DIR=/run/tapkvm-server
EXPOSE 443 80
ENTRYPOINT ["tapkvm-entrypoint"]
CMD ["serve"]

# ---------------------------------------------------- e2e tester (compose.test.yml)
# Real third-party clients for the Home Assistant checks (D43): ffmpeg reads
# the RTSP camera, mosquitto-clients talk to the MQTT broker.
FROM runtime AS tester
# curl from backports: 7.88 of bookworm loses an HTTP/2 answer that comes before the server
# read the body (exit 92, no status). 8.14 does not.
RUN echo 'deb http://deb.debian.org/debian bookworm-backports main' > /etc/apt/sources.list.d/backports.list \
 && apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      ffmpeg mosquitto-clients curl/bookworm-backports libcurl4/bookworm-backports \
 && rm -rf /var/lib/apt/lists/*

# Default target: the plain runtime image (keeps the server image small).
FROM runtime
