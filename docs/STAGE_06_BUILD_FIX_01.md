# Stage 06 — Build fix 01

GitHub Actions run log `logs_134062150242.zip`: cargo check failed at crates/flight/src/lib.rs:217 with an expression in a pattern and two E0425 errors. Replaced `Some(i.as_str())` with a binding to the usize index from a typed map. The per-date minimum selection algorithm is unchanged. Added Rust regression test for repeated dates and both higher and lower fares. No workflow, deployment or business scope changes.

Local checks: 107 Python tests passed, preview scope validation passed, static route cross-check 121 fixtures / 484 comparisons passed. Rust compiler unavailable in this environment; cargo check, Rust tests, Clippy, WASM build, Worker build and deployment are not verified. Keep the production gate closed. Replace the previous ZIP with this same filename; do not upload two ZIPs simultaneously.
