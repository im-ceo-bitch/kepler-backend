# Kepler Backend — Stage 06 installation candidate

Cumulative Rust implementation for Stages 02–06, including Stage 01 baseline documentation. Not production-ready: Stages 03–06 have outstanding functionality; Rust compilation and runtime acceptance remain pending.

Install `apply-backend-update.yml` and `deploy-iumrah-backend.yml` separately in `.github/workflows/`. Upload this ZIP unchanged to the root of `main` (only one update ZIP at a time). Apply Kepler Backend ZIP update validates the snapshot, compiles/tests Rust and builds WebAssembly, then commits sources and Cargo.lock and removes the ZIP only on success. If validation fails, retain the ZIP and inspect the failing step.

After successful application, run Deploy iumrah backend manually with target `preview` and confirmation `PREVIEW`. Production remains blocked. Preview databases do not contain real production data; this snapshot contains no reviewed production migrations. Do not treat preview as full service availability.

See [Stage 05–06 report](docs/STAGE_05_06_REPORT.md) and [master plan](docs/MASTER_PLAN_RU.md).
