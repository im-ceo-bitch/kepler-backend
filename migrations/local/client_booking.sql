-- Isolated HOTELS_DB only. No secrets or contact information in retry receipts.
CREATE TABLE IF NOT EXISTS ios_booking_claims (
  request_id TEXT PRIMARY KEY NOT NULL,
  booking_id TEXT NOT NULL UNIQUE,
  proof_hash TEXT NOT NULL UNIQUE,
  quote_id TEXT NOT NULL UNIQUE,
  fingerprint TEXT NOT NULL,
  created_at TEXT NOT NULL,
  completed_at TEXT
);
