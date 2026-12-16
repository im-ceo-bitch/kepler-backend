# Kepler Backend — Stage 06 build audit candidate

Cumulative Rust implementation through Stage 06, not production-ready. Build Fix 05 addresses all three E0597 diagnostics from the previous CI run, which passed 35 native Rust tests and native Clippy but failed WASM compilation and WASM Clippy. This revision passed offline checks but has not been compiled on the current host.

Install the separate `apply-backend-update.yml` and `deploy-iumrah-backend.yml` workflows once. Upload one update ZIP unchanged to the root of `main`. The extraction workflow validates the archive, commits files, removes the ZIP, and dispatches the separate Deploy workflow automatically. No compiler runs in the extractor; no manual input fields are needed.

Deploy checks native Rust and WASM compilation, tests, builds the Worker, and runs the local HTTP tests before preview deployment. Production remains blocked. Preview D1 contains no production data and there are no reviewed production migrations in this candidate.

See [build audit](docs/STAGE_06_BUILD_FIX_05.md), [Stage 05–06 report](docs/STAGE_05_06_REPORT.md) and [master plan](docs/MASTER_PLAN_RU.md).
