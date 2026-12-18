# Kepler Backend — cumulative Rust migration candidate

Baseline: Stage 06, commit `dc072ca8c5b9faf96a3f27e4293dfaf82ae93e13`.
The migration candidate retains the earlier preview-only architecture and adds
Care, booking recovery, localized booking itinerary, public assets, UTC schedule
selection, sealed dated quotes, immutable pricing commit, Smart Data ranking,
booking controls and the Friends ledger/dashboard.
Fixtures only; provider transport and full legacy migration are not certified.

## Apply with the existing workflow

Upload this cumulative `kepler-backend-update-*.zip` unchanged to the root of
`main` on the received Stage 06 baseline or after the previous cumulative Block 03 update. The existing **Apply Kepler Backend ZIP
update** workflow extracts the files, skips protected paths, removes the ZIP
and commits the result. Wait for that commit, then manually run **Deploy iumrah
backend** on the updated main branch, as in the existing workflow.
Do not stack older archives. No replacement workflow or installer is required.
Python files inside this archive are tests/checks only, not server runtime.
The included manifest is informational for the existing inline extractor.

## Safety

No production routes, cron, Cloudflare production DB or iOS URL changes.
`PRODUCTION_READY=false` and Stage 06 remain unchanged. Keep the legacy
deployment running. Do not delete the iOS backend source until complete
migration and verified production cutover. See [migration audit](docs/RUST_MIGRATION_CUMULATIVE_RU.md).
