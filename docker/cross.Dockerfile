# syntax=docker/dockerfile:1.7
# Cross-compilation image for scripts/build-all.sh (docs/BUILD.md).
# Pinned: Rust 1.100.1, zig 0.17.1 (checksum-verified), cargo-zigbuild 0.24.1.
# zig provides the C cross-compilers/linkers for ring, SQLite and openh264, so
# no per-target GCC toolchains or sysroots are needed for the musl targets.
# (-2 in the image tag: the ARM viewer libraries and targets below were added;
#  -3: the x64 sound library, so the x64 Linux viewer is built here too, D131;
#  -4: zig owned by root and its ARM glibc header made here, so a build as any
#  user works, 1.0.15; -5: the macOS target and zig wrappers, to check that
#  macOS compiles, 1.0.15; -6: no ARMv6, D194; -7: nasm, without it openh264 is
#  compiled for x64 with no assembly and is much slower, 1.6.0.)
FROM rust:1.100.1-bookworm
ARG ZIG_VERSION=0.17.1
ARG ZIG_SHA256=3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends xz-utils file nasm \
 && rm -rf /var/lib/apt/lists/* \
 && curl -fsSL -o /tmp/zig.tar.xz "https://ziglang.org/download/${ZIG_VERSION}/zig-x86_64-linux-${ZIG_VERSION}.tar.xz" \
 && echo "${ZIG_SHA256}  /tmp/zig.tar.xz" | sha256sum -c - \
 && mkdir -p /opt/zig && tar -xJf /tmp/zig.tar.xz -C /opt/zig --strip-components=1 --no-same-owner && rm /tmp/zig.tar.xz
ENV PATH=/opt/zig:$PATH
RUN rustup component add rustfmt clippy \
 && cargo install --locked cargo-zigbuild@0.24.1 \
 && rustup target add armv7-unknown-linux-musleabihf \
      aarch64-unknown-linux-musl riscv64gc-unknown-linux-musl x86_64-unknown-linux-musl x86_64-pc-windows-gnu
# Desktop viewers for ARM Linux and everything for Windows on ARM (D126): the
# viewer links the system's sound library, so Debian's ARM copies of it are
# installed next to the x64 one; zig is the cross-linker, as for the rest.
RUN dpkg --add-architecture arm64 && dpkg --add-architecture armhf \
 && apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      pkg-config libasound2-dev libasound2-dev:arm64 libasound2-dev:armhf \
 && rm -rf /var/lib/apt/lists/* \
 && rustup target add aarch64-unknown-linux-gnu armv7-unknown-linux-gnueabihf aarch64-pc-windows-gnullvm
# cargo-zigbuild adds a header to zig's glibc for 32-bit ARM the first time it
# builds for it (lib/libc/glibc/sysdeps/arm/arm-features.h). Builds run as the
# caller's user (build-all.sh: --user), who can't write to zig's folder: zig's
# archive gave it to uid 1000, which only matched by chance (GitHub's runners
# are 1001). One small build here, as root, makes the header.
RUN cd /tmp && cargo new -q --bin zig-arm && cd zig-arm \
 && cargo zigbuild -q --target armv7-unknown-linux-gnueabihf \
 && test -f /opt/zig/lib/libc/glibc/sysdeps/arm/arm-features.h \
 && cd / && rm -rf /tmp/zig-arm /root/.cache/zig
WORKDIR /work
# macOS, checked only (scripts/lib/check-macos.sh: cargo check, nothing linked:
# linking needs Apple's SDK, which only a Mac may use). zig compiles the C and
# C++ of ring and openh264 for it; these wrappers drop the --target cc-rs adds,
# which zig doesn't take. The macOS builds themselves: scripts/build-macos.sh.
RUN rustup target add aarch64-apple-darwin \
 && for t in cc c++; do \
      printf '#!/bin/sh\nfor a; do shift; case "$a" in --target=*) ;; *) set -- "$@" "$a" ;; esac; done\nexec zig %s -target aarch64-macos "$@"\n' "$t" > "/usr/local/bin/zig-macos-$t"; \
      chmod 755 "/usr/local/bin/zig-macos-$t"; \
    done \
 && printf '#!/bin/sh\nexec zig ar "$@"\n' > /usr/local/bin/zig-ar && chmod 755 /usr/local/bin/zig-ar
ENV CC_aarch64_apple_darwin=zig-macos-cc CXX_aarch64_apple_darwin=zig-macos-c++ AR_aarch64_apple_darwin=zig-ar
