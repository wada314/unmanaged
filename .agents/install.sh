#!/usr/bin/env bash
set -euo pipefail

# Ensure stable Rust toolchain has rustfmt, clippy, and the no_std target
# without replacing a preinstalled lower-layer toolchain in place (avoids OverlayFS EXDEV).
if rustup toolchain list | grep -q '^stable'; then
  rustup component add --toolchain stable rustfmt clippy
  rustup target add --toolchain stable x86_64-unknown-none
else
  rustup toolchain install stable --no-self-update \
    --component rustfmt,clippy \
    --target x86_64-unknown-none
fi

# Ensure nightly Rust toolchain has miri and rust-src for `cargo +nightly miri test`.
if rustup toolchain list | grep -q '^nightly'; then
  rustup component add --toolchain nightly miri rust-src \
    || rustup toolchain install nightly --no-self-update --component rustfmt,clippy,miri,rust-src
else
  rustup toolchain install nightly --no-self-update --component miri,rust-src
fi
