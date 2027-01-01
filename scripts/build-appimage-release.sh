#!/usr/bin/env bash
# Builds the release AppImage inside an old-glibc container, so it starts on older distributions.
# Needs podman (or CONTAINER=docker). Rust and the build cache live in two named volumes.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
image="quay.io/pypa/manylinux_2_28_x86_64@sha256:25a0492751807be11cf3023bb14f61d2a92c02f517ef386af7dc3939ae416d98"
glibc_max="2.28"
rust="$(sed -n 's/^rust-version = "\(.*\)"/\1/p' "$root/Cargo.toml")"

"${CONTAINER:-podman}" run --rm --security-opt label=disable \
    -v "$root:/src" -v fl-modman-cargo:/root/.cargo -v fl-modman-rustup:/root/.rustup \
    -w /src -e GLIBC_MAX="$glibc_max" -e RUST="$rust" "$image" bash -euo pipefail -c '
        dnf install -y -q systemd-devel >/dev/null
        command -v /root/.cargo/bin/cargo >/dev/null ||
            curl -fsS https://sh.rustup.rs | sh -s -- -y -q --profile minimal --default-toolchain none
        export PATH="/root/.cargo/bin:$PATH" CARGO_TARGET_DIR=/src/target/release-container
        rustup toolchain install "$RUST" --profile minimal >/dev/null && rustup default "$RUST" >/dev/null
        scripts/build-appimage.sh
        for bin in fl-modman-gui fl-modman; do
            need="$(objdump -T "$CARGO_TARGET_DIR/release/$bin" | grep -o "GLIBC_[0-9.]*" | sort -uV | tail -1)"
            [ "$(printf "%s\n" "GLIBC_$GLIBC_MAX" "$need" | sort -V | tail -1)" = "GLIBC_$GLIBC_MAX" ] ||
                { echo "$bin needs $need, above GLIBC_$GLIBC_MAX" >&2; exit 1; }
            echo "$bin: $need"
        done'
