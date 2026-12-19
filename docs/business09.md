# Business Critical Boundary 09 — Rust migration candidate

**Review / local fixture only. Not a production deploy.** This is a cumulative
candidate over the exact Business 01–08 preview applied to the original
kepler-backend-main.zip SHA-256
`c7ecc68549b820bd808f1774272139101a3b1557d23ff9e010bd2948e75eb892`.
No existing production routes are replaced. `PRODUCTION_READY=false` and the
previous loopback/fixture gates remain in place. No changes to worker identity,
secrets, provider access, migrations on live D1, payments, or deployment workflow.

## Changes
- `crates/pricing/src/operator_critical.rs`: manual package calculation, line-cent
  rounding, commission/discount, explicit city/service switches, safeguards against
  malformed costs and zero/negative totals. `check_manual_mutation` is a reusable
  compatibility guard for the existing booking/offer payload, but **not yet attached
  to a live mutation handler**. Manual costs are staff-entered estimates, not
  verified supplier prices or payment proofs.
- Booking-price preview reads trusted original rates, party and component labels
  from `HOTELS_DB.pilgrim_trips.pricing_snapshot_json`; rejects missing,
  completed, cancelled and tombstoned records, missing/duplicate components, or
  rates outside supported bounds. Client-provided markup and fee are ignored.
  The formula preserves the old $5 per traveler rounding; no write to override,
  booking price, checkout or settlement tables is performed.
- `operator_boundary.rs`: server-side plan/capacity and imported hotel validations,
  URL scheme/domain/Expedia-property checks, selected cover, rooms, duplicate
  images, bounded content and normalized draft name/room labels. Raw DOM
  acquisition, CAPTCHA/user verification, image selection and visual drafts stay
  in iOS WebKit. The Booking CDN allowlist does not prove that a photo belongs to
  a specific physical property; publishing is intentionally blocked.
- `operator_planning_http.rs` + `migrations/business09.sql`: actual server-side
  storage of draft products and departures in isolated local HOTELS_DB. Uses
  organization membership, verified account and primary device, fresh elevation,
  role, suspended-organization checks, compare-and-swap revision, bounded schema,
  500-record / 900000-byte aggregate quota. Existing product snapshot is retained
  on a historical departure edit; a new departure must reference a ready product.
  Validation does not reserve inventory, trigger sales, or change payment state.

## API
Existing staff cookie + verified Business device session:
`POST /api/admin/hotels/operator-validation/v1/manual-price`,
`booking-price`, `hotel-import`, `departure`.
Response: `{ok:true,result:<object>,preview:true}`. Booking and publication
permissions are always false. Invalid contracts return 422, unauthorized 401,
inactive fixture 503. No mutation is performed.

Existing personal Business bearer + device proof + primary device + step-up:
`GET /api/business/v1/organizations/{org}/planning`
returns `{ok:true,products:[],departures:[]}`.
`PUT /api/business/v1/organizations/{org}/planning/product/{UUID}` or
`departure/{UUID}` with `{expectedRevision,plan}` returns canonical server
`{ok:true,plan,validation}`. The records retain Swift Codable field names and
dates (seconds since Apple reference date); server computes Riyadh calendar days.
Empty/incomplete planning drafts may be stored, but validation explicitly says
whether ready for review. A revision mismatch returns 409. Write to a new
temporary table only; no real bookings, offers, or supplier inventory.

## Verification required before any activation
1. Verify the exact old snapshot and overlay using the review bundle manifest.
2. On a development machine install the Rust/WASM toolchain and run:
   `cargo test --workspace --locked`;
   `cargo check --workspace --locked --target wasm32-unknown-unknown`;
   `cargo build --release --locked --target wasm32-unknown-unknown`.
3. Build local Worker with existing worker-build tooling. Apply business09.sql to
   **local** HOTELS_DB after existing business migrations and run the two
   `scripts/smoke_business09_*.py` plus previous smoke tests.
4. Build the mobile target on Xcode from the matched snapshot. Keep the same
   navigation, screens, resources and AppConfig. No production UI calls the new
   adapter yet. Do not enable fixture flags on a publicly reachable Worker.
5. Before production: compare the true active main and D1 schema, finish legacy
   admin booking/offer/price/publish mutation parity, run the server-side guard
   at the actual write boundary, align booking/checkout/payment synchronization,
   reconcile local draft transfer with the correct selected organization and
   capture approvals, verify end-to-end with synthetic and isolated accounts.
   Do not trust client totals, UI validation, or a successful preview as payment
   evidence. Never switch routes before backups and rollback are rehearsed.

## Results in this workspace
The matched original Business 01–08 preview overlay was checked against every
one of its 66 base/result hashes. The 430 Python tests (including seven new
planning SQL cases) ran successfully. Mobile architecture suite: 133 run,
18 skipped, 115 passed; root identity check passed. The two new API/transport
files are the only Swift modifications, Views / Resources / ClientConfigurator
are unchanged. Rust compiler, WASM runtime and Xcode are not installed here;
Rust unit tests and local HTTP smoke scripts were authored but **not run**.
