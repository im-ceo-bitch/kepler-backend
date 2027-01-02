#!/bin/sh
set -eu
cd "$(dirname "$0")"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/gateway/target}"
cargo test --locked --manifest-path gateway/Cargo.toml
cargo build --locked --manifest-path gateway/Cargo.toml --release --target wasm32-unknown-unknown
wasm-bindgen "$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/kepler_ai_gateway.wasm" --target web --out-dir gateway/pkg --no-typescript
sh pricing/build.sh
RUN_WASM=1 node --test tests/*.test.mjs owner/*.test.mjs hotels.test.mjs
