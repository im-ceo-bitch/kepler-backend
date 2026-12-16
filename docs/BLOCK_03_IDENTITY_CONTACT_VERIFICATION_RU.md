# Block 03 — Identity & Security: Contact Verification 02

База: `kepler-backend-main 3.zip`, GitHub archive revision `9fcdcfb4a7e7d1de217139079675ba1dde9a9ba5`, Stage 06 / 0.6.0. Это законченное изменение одного контура, а не приёмка всего Identity Engine. STAGE=06; productionReady=false. Ни один workflow, Swift-файл, существующий Flight/Hotel/Package/Pricing engine или production SQL не меняется.

## Исходная реализация

`lattice-mobile-main.zip`: `Backend/IumrahBackend/package-engine/src/client-account-security.ts`: `startEmailVerification`, `confirmEmailVerification`, `startAccountPhoneVerification`, `confirmAccountPhoneVerification`, `createEmailChallenge`, `verifyEmailChallenge`, `createSMSChallenge`, `verifySMSChallenge`, `linkVerifiedEmail`, `linkVerifiedPhone`, `requireSecurityProof`, `sendDevSMSOTP`, `sendAccountEmail`, `ACCOUNT_EMAIL_COPY`. DDL SMS: `Backend/IumrahBackend/package-engine/schema-reference/0008_devsms_phone_verification.sql`. iOS: `Backend/PackageEngine/src/client-account-security.ts` — тот же контур, проверен отдельно. Канонический источник — Business Package Engine, не его дублирующая копия в `src/package-engine`.

## Реализованный объём

| POST route (prefix `/api/package/client/account`) | Implementation |
| --- | --- |
| `/email/start` | Normalization/validation, account/device/reauth proof, legacy purpose `verify_email`, hourly limit, PBKDF2 challenge, Resend payload, start audit. |
| `/email/confirm` | Verify OTP, scope to account, contact uniqueness, consume proof, upsert account email, update pilgrims.email, invalidate sibling verify_email challenges, audit, legacy response. |
| `/security/phone/start` | +998 normalization/validation, ownership collision, rate limit, OTP, DevSMS universal_otp template 1, provider metadata, start audit. |
| `/security/phone/confirm` | Verify OTP, scope to account, contact uniqueness, consume proof, upsert account phone, update pilgrims.phone, invalidate outstanding SMS challenges, audit, legacy response. |

`crates/identity/src/contact.rs` contains normalization, legacy localized text/HTML (ru/en/uz/uz-cyrl/tr/ar/id), CSPRNG UUID challenge IDs and 18-byte salt. `src/contact_delivery.rs` shares the original Resend transport with existing password recovery and implements DevSMS contact verification. No external delivery in preview; only seeded local challenges may be confirmed. Actual provider keys are neither bundled nor requested. `unicode-normalization = 0.1.24` added for NFKC; Cargo.lock remains a repository-level issue.

## Compatibility and explicit security deviations

- Original purpose names, D1 names, fields, max attempts (5), TTL (10 minutes), per account/address/IP hourly rate (5), PBKDF2-SHA256 100000 iterations, URL-safe base64, existing device and bearer auth and contact response keys retained.
- Unlike legacy multiple independent SQL writes, the final update uses one D1 batch with an authorization/audit marker, verifying the current session, device hash, proof ownership and expiration, exact OTP challenge contents, and contact uniqueness before any mutation. The valid code and proof are consumed only if the whole contact mutation succeeds. Legacy could consume a challenge/proof before a failed collision or partial write. This is a deliberate transaction/anti-replay correction, not a change to successful business behavior. Concurrent losers cannot update the contact or consume another account's proof.
- Reuses current Rust request-size limit, preview gate, outbound timeout (8s) and redirect rejection; invalid/untyped JSON fields are treated as absent. JavaScript's coercion of non-string input and isolated UTF-16 surrogate handling are not identical, nor are all Unicode-version edge cases established. Ordinary client string contracts preserved. Provider responses are not logged, and failure does not expose OTP.
- The original primary-device recovery flow accepts the same `verify_email`/`verify_phone` challenge purposes used by other operations. Before porting this, check intended binding to a previously verified destination and recovery intent; no new primary recovery or OAuth path enabled here. Other registration, login OTP, activation, booking phone, friends, wallet, staff and public resolver flows remain outstanding.

## Tests

188 Python/SQLite cases passed (177 pre-existing + 11 added); 121 route fixtures / 484 static comparisons; exact HTTP seed verified; preview/preflight checks. The existing CI now includes added tests through `scripts/test_identity_sql.py`, `scripts/smoke_identity.py`, `scripts/smoke_worker.py`, and native `contact_parity.rs` (3 tests). The HTTP fixtures contain synthetic data, not real recipients. No live provider calls. Native Rust compile/test, WASM, Clippy, workerd HTTP, remote D1/Worker deployment and runtime timing are NOT verified in this environment: no cargo/rustc/wrangler available, Rust toolchain host DNS unreachable. CI must pass before acceptance. No CI quality gate is removed or weakened.

## Installation

Upload only `kepler-backend-update-stage-06-identity-contact-02.zip` at repository root of exact matching main. Existing Apply Backend Update validates SHA-256 before/after for every file and dispatches Deploy iumrah Backend. Do not bypass a hash mismatch; do not advance STAGE or enable production. If main has since changed, rebase against a fresh archive.
