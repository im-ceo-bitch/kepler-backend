#!/usr/bin/env bash
set -euo pipefail
# These suites use Python assertions; never allow optimization to disable them.
unset PYTHONOPTIMIZE
cd "$(dirname "$0")/.."
# Keep all independent check results, without letting a failed build publish.
# GitHub groups expose which exact compiler/runner phase failed.
failed=()
check() {
  local label=$1; shift
  printf '\n::group::%s\n' "$label"
  local rc=0
  "$@" || rc=$?
  printf '::endgroup::\n'
  if ((rc != 0)); then
    printf '::error title=Kepler quality gate::%s failed (exit %d)\n' "$label" "$rc"
    failed+=("$label ($rc)")
  else
    printf 'PASS: %s\n' "$label"
  fi
  return 0
}
require_clean() {
  if ((${#failed[@]})); then
    printf 'FAILED quality gates:\n'
    printf ' - %s\n' "${failed[@]}"
    exit 1
  fi
}
check 'Release foundation preflight' python3 scripts/release_foundation.py preflight
check 'Preview configuration' python3 scripts/check_preview.py
check 'Route contract' python3 scripts/check_route_source.py
for name in update identity_sql login_sql security_sql flight_sql completion_sql hotel_package_sql foundation blocks_03_04 device_registration_sql ignav_cache_sql; do
  check "Python $name" python3 "scripts/test_${name}.py"
done
check 'SQLite smoke seed' python3 scripts/check_smoke_seed.py
require_clean

# Formatting runs only in the disposable deployment checkout.
check 'Rust formatting' cargo fmt --all
check 'Rust format verification' cargo fmt --all -- --check
if [[ ! -f Cargo.lock ]]; then
  check 'Dependency lock' cargo generate-lockfile
fi
require_clean
lock_hash=$(sha256sum Cargo.lock)
# The Worker modules are gated by cfg(wasm32); native cargo test does not
# compile them. Check the actual deployment target first, then run independent
# native checks even if WASM fails, so one CI run reports both error sets.
check 'WASM compilation (all server modules)' cargo check --workspace --target wasm32-unknown-unknown --locked
check 'Native Rust tests' cargo test --workspace --locked
check 'Native Clippy' cargo clippy --workspace --all-targets --locked
check 'WASM Clippy' cargo clippy --workspace --target wasm32-unknown-unknown --locked
require_clean

# A failed check never reaches a bundle or the credential-bearing deploy job.
check 'Remove stale release output' python3 scripts/release_foundation.py clean
require_clean
check 'Cloudflare Rust bundle (dry run)' wrangler deploy --dry-run --config wrangler.json --outdir .wrangler/dry-run
require_clean
check 'Record tested release SHA-256 inventory' python3 scripts/release_foundation.py record
require_clean
check 'HTTP smoke (unconfigured preview)' python3 scripts/smoke_worker.py
check 'HTTP smoke (isolated D1 fixtures)' python3 scripts/smoke_identity.py
check 'Verify tested release SHA-256 inventory' python3 scripts/release_foundation.py verify
check 'Dependency lock unchanged' bash -c 'printf "%s\n" "$1" | sha256sum --check --status' _ "$lock_hash"
require_clean
printf 'PASS: all Kepler quality gates\n'
