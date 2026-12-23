# Kepler — Business architecture & branding
Base af0a7fc668f1cad220b21d88a8236804a0587801. The existing independent BUSINESS_DB/native authentication realm and migration business10 remain untouched.

## Additive API
All routes use existing bearer/device authentication. Production commercial gate is unchanged.
- GET organizations/domain-availability/{label}: checks the globally unique kb_org.slug; both .iumrah.uz and .iumrah.app aliases use the same label. Reserved labels rejected. Availability is advisory, confirmed by atomic insert. No DNS/TLS/publication.
- POST organizations: name, slug, requestID, workspace {country,city,currency,email,phone,accent,logo}. Atomic D1 batch writes organization and versioned kb_draft and returns only exact matching idempotent receipt. One organization or active membership per UID; preexisting multi-company records are retained. Legacy small create commands accepted for compatibility.
- Directory adds integer workspaceReady (0/1), backwards-compatible. Addresses are locked when workspace is configured.
- GET organizations/{id}/branding returns {ok,items:[{version,payload}]}; payload null if absent, otherwise current company accent/logo/location/currency and owner-only contacts. Tenant role checked at SQL level.
- PUT organizations/{id}/branding: owner only; optimistic draft version; preserves legalName/travel options. Country change resets review like existing trigger; pure branding update does not grant verification. Logo validated as bounded base64 PNG, dimensions, chunk boundaries and CRC; no DDL or KV dependency. Existing native profile writes preserve nested workspace.
- POST organizations/{id}/invites with role only: random opaque token, stored as digest, one use, 24 hours. Legacy email-bound code acceptance retained. Owners or existing active members cannot join a second organization. Retry by original accepted member only, revocation enforced.
- Existing legal verification statuses remain read-only; administrative review and document intake are not implemented in this update. The /ops gate stays closed. No client or website files changed.

## Install and verify
Use existing ZIP apply and Deploy YAML without changing it. No migration files or workflow/config changes. The JSON extension works with existing kb_draft schema and existing SQL migration hashes.
Python SQLite regression suite: 450 passed; static route comparisons 484 passed; Node crypto oracle 2 passed. New compiled Worker HTTP acceptance smoke is integrated in the existing CI workflow; not run locally (no Rust/WASM compiler or Wrangler in this environment). Wait for CI before deploying mobile. No live deployment performed.
