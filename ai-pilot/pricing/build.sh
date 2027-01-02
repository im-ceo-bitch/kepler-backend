#!/bin/sh
set -eu
cd "$(dirname "$0")"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
ROOT="$(cd ../.. && pwd -P)"
if [ -z "${RUSTFLAGS:-}${CARGO_ENCODED_RUSTFLAGS:-}" ]; then
    CARGO_ENCODED_RUSTFLAGS="$(printf '%s\037%s' \
        "--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}/registry/src=/cargo" \
        "--remap-path-prefix=$ROOT=/kepler")"
    export CARGO_ENCODED_RUSTFLAGS
fi
cargo build --locked --release --target wasm32-unknown-unknown --lib
wasm-bindgen "$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/iumrah_ai_estimates.wasm" \
    --target web --no-typescript --out-name retail --out-dir pkg
cargo test --locked --lib
cargo build --locked --example reference
KEPLER_REFERENCE="$CARGO_TARGET_DIR/debug/examples/reference" node --test pricing.test.mjs
