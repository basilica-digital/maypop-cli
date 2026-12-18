#!/bin/sh
set -eu

toolchain=nightly-2026-10-21
if ! formatter="$(rustup which --toolchain "$toolchain" rustfmt 2>/dev/null)"; then
    rustup toolchain install "$toolchain" --profile minimal --component rustfmt
    formatter="$(rustup which --toolchain "$toolchain" rustfmt)"
fi

RUSTFMT="$formatter" exec cargo fmt --all "$@"
