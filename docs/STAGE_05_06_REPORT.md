# Stage 05–06 — Hotel Intelligence / Package & Pricing (candidate)

## Scope and acceptance
Only the new Rust server code is delivered. No production deployment, database migration, provider calls, or changes to the iOS/Business repositories. The new routes are local-fixture gated. `STAGE=06` means latest work scope, not acceptance. Stage 02 build and remaining Stage 03–04 contracts remain open.

## Stage 05
- Rust internal D1 price resolver, manual override precedence, last accepted cached price, room ownership checks and source URL projection.
- Published-only public catalog, room categories, pricing-sources and recommended primary hotel/fallback lookup. Existing table schemas used verbatim in synthetic SQLite fixtures. No auto-seeding or production writes; room categories must already exist.
- Public catalog retains source status when showing a usable last-known price; manual override remains effective.
- Remaining: full hotel detail and translations, R2 image delivery, Business CRUD/import/publish, price-refresh maintenance, live Booking/Expedia source validation and Nuitee rate/reservation flow, supplier-specific parsing, browser/Workflow runtime compatibility. No full stage acceptance.

## Stage 06
- Port of canonical `pricing.ts` calculation, `trip-summary-pricing.mjs` component allocation (9% support, 2% payment), adult room policy, unselected estimates and storefront preview. Legacy markups 25/35%, $5 rounding, existing transfer/visa/meal/guide and add-on rules preserved in code; verification requires Cargo parity.
- Verified-flight stay-plan and published Smart ranking algorithms. Storefront quote reads only D1 rates; no client costs used. Smart published path is local fixture only; Aviasales data path remains unavailable. Full dated `/api/package/quote` deliberately stays closed.
- Internal q1 AES-256-GCM seal/unseal module, compatible envelope structure, key derivation, cryptographic random nonce and expiration; WebCrypto synthetic vector. Not wired to production issuance/commit.
- Remaining: provider-specific quote resolution (IGNA/Aviasales/mixed/Nuitee), complete Smart data path, dynamic package generation across dates, manual/business/official quote endpoint orchestration, room approval and meal supplier rules, quote issuance/commit and compatibility with booking gateway. No booking proof exposed.

## Verification
- 19 new SQLite tests on exact Rust SQL constants, 70 previous SQLite tests, 18 ZIP tests passed. Static router checks 121/121 (484 comparisons), 663 source-file hashes across 3 archives verified.
- 112 legacy pricing executions, 72 legacy stay executions and 24 legacy published Smart executions = 208 reference scenarios for Cargo tests, not Rust test passes. Reference generation used canonical Business Package Engine algorithms, transpiled in a disposable directory; no legacy code added to runtime. One synthetic WebCrypto q1 vector.
- Rust/Cargo not installed; Cargo test, Clippy, wasm build and workerd HTTP tests NOT run. New crates change dependencies: regenerate Cargo.lock and run the complete quality gate in an isolated branch; do not deploy production. New local HTTP smoke assertions were syntax checked only.
- Production remains disabled and no external supplier called.
