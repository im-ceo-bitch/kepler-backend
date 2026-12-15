# Stage 06 — build audit 04

## Evidence
- Latest available attached log: `logs_134082491714.zip`, 35 native Rust tests passed, then Clippy error `manual_range_patterns`. No later failure log was attached. Public GitHub run #3 showed the job but required login to view logs.
- Build Fix 03 source is the starting point; its range-pattern fix and all existing tests remain.
- Current host has no `cargo`, `rustc` or `rustup`. Toolchain download DNS failed. No claim of successful compilation, WASM build, HTTP execution or Cloudflare deployment for this revision.

## Changes
- `src/recovery_http.rs`: own the `Fetch` value until its future completes, rather than borrowing a temporary across `select().await`.
- `Cargo.toml`: preserve WebAssembly feature metadata using `strip = "debuginfo"`, following Cloudflare's Rust guidance. `strip = true` is incompatible with current wasm-bindgen. Reference: https://developers.cloudflare.com/workers/languages/rust/ and https://github.com/cloudflare/workers-rs/issues/1014.
- `scripts/quality_gate.sh`: label each independent check, check actual WASM target first, report both native and WASM failures in one CI run. All actual compile/test errors still block bundle/deploy. Existing ordinary Clippy warnings remain advisory. No bypass or production switch.
- `scripts/smoke_worker.py`: test the already built Worker without invoking its custom build hook again. Keep all original HTTP assertions.
- `scripts/smoke_identity.py` and `scripts/check_smoke_seed.py`: use the same seed builder for local HTTP and offline SQLite validation, with foreign keys enabled. No test case removed or altered.
- README now matches separate auto-dispatched workflows. Neither GitHub Actions file is included or replaced.

## Local validation
107 existing Python unit tests; 121 route fixtures / 484 comparisons; both exact HTTP SQL seeds executed on SQLite with foreign-key and integrity checks; TOML, JSON, Python and Bash parsing. Gate error handling tested with simulated Cargo commands (not compilation). Stage remains 06, productionReady=false. No production changes.
