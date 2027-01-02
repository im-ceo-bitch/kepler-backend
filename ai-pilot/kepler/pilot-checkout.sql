-- PILOT_HOTELS_DB only. No customer input, credentials or provider bindings.
CREATE TABLE IF NOT EXISTS pilot_checkout (
  request_id TEXT PRIMARY KEY CHECK(length(request_id)=36),
  subject TEXT NOT NULL CHECK(length(subject)=64),
  quote_id TEXT NOT NULL UNIQUE CHECK(length(quote_id)=36),
  fingerprint TEXT NOT NULL CHECK(length(fingerprint)=64),
  locale TEXT NOT NULL,
  booking TEXT NOT NULL,
  sealed TEXT NOT NULL,
  expires INTEGER NOT NULL,
  confirmed INTEGER,
  booking_id TEXT UNIQUE,
  CHECK(confirmed IS NULL OR confirmed < expires),
  CHECK(booking_id IS NULL OR confirmed IS NOT NULL)
);
CREATE INDEX IF NOT EXISTS pilot_checkout_scope ON pilot_checkout(subject,booking_id);
