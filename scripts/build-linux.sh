#!/usr/bin/env bash
# Builds the Linux release of rho-ui, target/release/rho-ui, against the
# glibc 2.28 of AlmaLinux 8, so it runs on any Linux with that glibc or a
# later one. release.yml runs it once .github/actions/setup and `cargo fetch`
# have run and target/web-gz holds the web build; check-linux.sh then checks
# what it built.
#
# Its GCC links what an old libstdc++ lacks into the program. GCC 13, not the
# image's own 14, which made QuickJS (rquickjs 0.11), the engine that draws
# Mermaid diagrams, up to 2.5 times slower (run 51176605543), on Ubuntu 24.04
# too. Rust, Zig, cargo's downloads and Ghostty's source are this machine's,
# mounted where they are here.
set -euo pipefail

# 2026.12.19-1. To move it, take a newer tag's digest from
# https://quay.io/repository/pypa/manylinux_2_28_x86_64?tab=tags
IMAGE="quay.io/pypa/manylinux_2_28_x86_64@sha256:70ef1f19865cfe172f19bc340a8937d119f29a00822803ae3f1880a6e5ae4de7"

cd "$(dirname "$0")/.."

# GCC, the libclang with which nsh's QuickJS reads its C headers, and what
# .github/actions/setup installs with apt, by AlmaLinux's names. Bounded, as
# there: a mirror that stops answering must not hold the job.
timeout 10m docker build --tag rho-ui-build-linux - <<DOCKERFILE
FROM $IMAGE
RUN dnf install -y --setopt=timeout=30 --setopt=retries=3 --enablerepo=powertools \
  gcc-toolset-13-gcc gcc-toolset-13-gcc-c++ clang-libs \
  fontconfig-devel wayland-devel libxkbcommon-devel libxkbcommon-x11-devel libX11-devel libxcb-devel
ENV PATH=/opt/rh/gcc-toolset-13/root/usr/bin:\$PATH
DOCKERFILE

# The toolchains themselves, not mise's or rustup's shims, ahead of the
# image's own PATH, which has GCC.
rust="$(rustc --print sysroot)"
zig="$(mise which zig)"
docker run --rm --user "$(id -u):$(id -g)" \
  --volume "$HOME:$HOME" --volume "$PWD:$PWD" --workdir "$PWD" \
  --env HOME --env CARGO_HOME --env CARGO_TERM_COLOR --env GHOSTTY_SOURCE_DIR --env RHO_UI_RELEASE \
  rho-ui-build-linux \
  bash -c 'PATH="$1:$PATH" exec cargo build --locked --release -p rho-ui --features web' bash "$rust/bin:$(dirname "$zig")"
