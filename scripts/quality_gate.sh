#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
python3 scripts/check_preview.py
python3 scripts/check_route_source.py
python3 scripts/test_update.py
python3 scripts/test_identity_sql.py
python3 scripts/test_login_sql.py
python3 scripts/test_security_sql.py
python3 scripts/test_flight_sql.py
python3 scripts/test_completion_sql.py
python3 scripts/test_hotel_package_sql.py
# Normalize formatting in the disposable CI checkout. Formatting alone is
# never published by the update workflow; Cargo.lock is exported separately.
cargo fmt --all
cargo fmt --all -- --check
if [[ ! -f Cargo.lock ]]; then
  cargo generate-lockfile
fi
lock_hash=$(sha256sum Cargo.lock)
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo check --workspace --target wasm32-unknown-unknown --locked
cargo clippy --workspace --target wasm32-unknown-unknown --locked -- -D warnings
# worker-build 0.8.7 is paired with workers-rs 0.8.7 in CI.
wrangler deploy --dry-run --config wrangler.json --outdir .wrangler/dry-run
# Verify the runtime bundle (not merely cargo check).
test -f build/index.js
find build -type f -name '*.wasm' -print -quit | grep -q .
python3 scripts/smoke_worker.py
python3 scripts/smoke_identity.py
printf '%s\n' "$lock_hash" | sha256sum --check --status
