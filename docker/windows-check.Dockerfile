# The Windows check as GitHub's computers do it: Ubuntu 24.04 with its own mingw-w64
# (scripts/lib/check-windows.sh --ubuntu). The cross image links with zig, which hides faults.
FROM ubuntu:24.04
ARG RUST
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      ca-certificates g++ libc6-dev mingw-w64 nasm pkg-config rustup \
 && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_HOME=/opt/rustup
RUN rustup toolchain install "$RUST" --profile minimal --no-self-update -t x86_64-pc-windows-gnu && rustup default "$RUST" && chmod -R a+rX /opt/rustup
