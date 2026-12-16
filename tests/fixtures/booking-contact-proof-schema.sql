CREATE TABLE IF NOT EXISTS iumrah_guest_booking_email_challenges (
    id TEXT PRIMARY KEY, email TEXT NOT NULL, salt TEXT NOT NULL, code_hash TEXT NOT NULL,
    created_at TEXT NOT NULL, expires_at TEXT NOT NULL, ip_hash TEXT NOT NULL DEFAULT '',
    attempts INTEGER NOT NULL DEFAULT 0, verified_at TEXT, verification_token_hash TEXT UNIQUE,
    proof_expires_at TEXT, consumed_at TEXT, booking_id TEXT
  );
CREATE TABLE IF NOT EXISTS iumrah_guest_booking_phone_challenges (
  id TEXT PRIMARY KEY,
  phone TEXT NOT NULL,
  salt TEXT NOT NULL,
  code_hash TEXT NOT NULL,
  created_at TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  attempts INTEGER NOT NULL DEFAULT 0,
  ip_hash TEXT NOT NULL DEFAULT '',
  verified_at TEXT,
  verification_token_hash TEXT UNIQUE,
  proof_expires_at TEXT,
  consumed_at TEXT,
  booking_id TEXT
);
