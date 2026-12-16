# Stage 06 — Build Fix 05 (2026-12-16)

Base commit: `3f5afa65fdc240d7b317e0afd83d6d7106c60b41` (the attached repository ZIP). Failure evidence: `logs_134099775819.zip`, build job.

## Changes
- `src/aero_provider.rs`: fix E0597 for `signal`; make the `select(...).await` match a local statement and return its owned result. Preserve the timeout, abort and response validation branches.
- `src/recovery_http.rs`: fix both E0597 diagnostics (`fetch`, `signal`) with the same lifetime correction. Preserve the explicit `Fetch` binding introduced in Fix 04 and the eight-second cancellation behavior.
- Root `Cargo.toml`: declare server-only dependencies under the existing WASM target table. Native tests still build all workspace member crates. Remove unused direct `serde` dependencies in hotel, package and pricing crates; retain `serde_json` and actual dependencies. No dependency version upgrades, changes to the Rust edition or new external libraries.
- Keep all previous stages, API contracts, fixture data, test cases, workflows and deployment safeguards. No migrations, live calls, production activation or deployment.

## Verification
| Check | Result |
|---|---|
| Python unit/SQLite tests | 107 passed on this revision |
| Static route source cross-check | 121 fixtures / 484 comparisons passed (not Rust execution) |
| Exact smoke SQL seeds | Both passed with FK and integrity checks |
| Python/TOML/JSON/YAML/Bash syntax | Passed |
| Previous GitHub run (before this revision) | 35 native Rust tests and native Clippy passed; WASM check and WASM Clippy failed with three E0597 errors |
| Current Rust compile / Clippy / WASM bundle / HTTP smoke | Not run: cargo, rustc, rustup and Wrangler absent; Rust download DNS failed |
| Remote Cloudflare/D1 | Not accessed or changed |

All confirmed compile errors in the attached log have a source-level fix matching rustc's own diagnostic. The screenshot's report of successful WASM/Clippy/bundle on a patched copy is third-party evidence, not a new run on this archive. Runtime verification and the full CI gates remain required. No checks are disabled.

Cargo.lock was absent from the source archive. The existing workflow generates it and locks checks within a run. A real resolved lockfile should be committed after a successful CI run to ensure repeatability between runs; no synthetic lockfile is supplied. Yanked dependency warnings in the prior log were from installing worker-build using its upstream lockfile, not the cause of this failure.

## Install
Upload only `kepler-backend-update-06-build-fix-05.zip` unchanged to the root of `main` in the repository matching the attached base. The existing Apply Backend Update workflow validates before/after SHA-256 hashes and triggers Deploy after publishing. If a base hash differs, stop and use the current repository snapshot rather than forcing replacement. Stage remains `06`, `PRODUCTION_READY=false`. Deploy must finish all existing gates before preview publication.
