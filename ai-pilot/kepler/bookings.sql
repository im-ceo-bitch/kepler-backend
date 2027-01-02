CREATE TABLE pilot_guest_access (
  booking_id TEXT PRIMARY KEY REFERENCES bookings(id),
  token_hash TEXT NOT NULL CHECK(length(token_hash)=64),
  issued_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL CHECK(expires_at-issued_at BETWEEN 1 AND 3600),
  revoked_at INTEGER
);
