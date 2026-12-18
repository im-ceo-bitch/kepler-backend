-- Canonical Business bootstrap-v21 and migration 0044. Local fixtures only.

CREATE TABLE IF NOT EXISTS booking_number_sequence (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  next_number INTEGER NOT NULL CHECK (next_number >= 1)
);

CREATE TABLE IF NOT EXISTS booking_tombstones (
  booking_id TEXT PRIMARY KEY,
  deleted_by TEXT,
  deleted_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS pending_package_pricing_reports (
  booking_id TEXT PRIMARY KEY,
  quote_id TEXT NOT NULL,
  pricing_version TEXT NOT NULL,
  pricing_snapshot_json TEXT NOT NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS booking_payment_receipts (
  id TEXT PRIMARY KEY,
  booking_id TEXT NOT NULL,
  payment_method TEXT NOT NULL CHECK (payment_method IN ('visa','payme','humo','other')),
  object_key TEXT NOT NULL UNIQUE,
  content_type TEXT NOT NULL,
  byte_size INTEGER NOT NULL DEFAULT 0,
  note TEXT NOT NULL DEFAULT '',
  review_status TEXT NOT NULL DEFAULT 'submitted' CHECK (review_status IN ('submitted','approved','rejected')),
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  reviewed_at TEXT,
  reviewed_by TEXT
);

CREATE TABLE IF NOT EXISTS booking_receipt_reviews_v3 (
  receipt_id TEXT PRIMARY KEY, booking_id TEXT NOT NULL,
  amount_cents INTEGER NOT NULL CHECK(amount_cents>=0), currency TEXT NOT NULL DEFAULT 'USD' CHECK(currency='USD'),
  decision TEXT NOT NULL CHECK(decision IN ('approved','rejected')),
  reason TEXT NOT NULL DEFAULT '', reviewed_by TEXT NOT NULL, reviewed_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS booking_payment_reconciliation_v3 (booking_id TEXT PRIMARY KEY, added_cents INTEGER NOT NULL CHECK(added_cents>=0), reference TEXT NOT NULL, reason TEXT NOT NULL, actor TEXT NOT NULL, created_at TEXT NOT NULL);

CREATE TABLE IF NOT EXISTS iumrah_friends_credit_ledger (
  id TEXT PRIMARY KEY,
  pilgrim_id INTEGER NOT NULL,
  amount_usd REAL NOT NULL,
  source_type TEXT NOT NULL,
  source_id TEXT NOT NULL,
  booking_id TEXT,
  created_at TEXT NOT NULL,
  UNIQUE (source_type, source_id),
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS team_members (
  id TEXT PRIMARY KEY,
  staff_login TEXT,
  first_name TEXT NOT NULL DEFAULT '',
  last_name TEXT NOT NULL DEFAULT '',
  role_kind TEXT NOT NULL DEFAULT 'guide' CHECK (role_kind IN ('owner','guide','manager','operations')),
  role_title TEXT NOT NULL DEFAULT '',
  phone_uz TEXT NOT NULL DEFAULT '',
  phone_sa TEXT NOT NULL DEFAULT '',
  telegram TEXT NOT NULL DEFAULT '',
  whatsapp TEXT NOT NULL DEFAULT '',
  instagram TEXT NOT NULL DEFAULT '',
  bio TEXT NOT NULL DEFAULT '',
  public_slug TEXT NOT NULL UNIQUE,
  public_visible INTEGER NOT NULL DEFAULT 1 CHECK (public_visible IN (0,1)),
  active INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0,1)),
  is_owner INTEGER NOT NULL DEFAULT 0 CHECK (is_owner IN (0,1)),
  sort_order INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
, photo_object_key TEXT, photo_content_type TEXT);

CREATE TABLE IF NOT EXISTS trip_assignments (
  booking_id TEXT PRIMARY KEY,
  makkah_hotel_id TEXT,
  madinah_hotel_id TEXT,
  guide_team_member_id TEXT,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  FOREIGN KEY (makkah_hotel_id) REFERENCES hotels(id) ON DELETE SET NULL,
  FOREIGN KEY (madinah_hotel_id) REFERENCES hotels(id) ON DELETE SET NULL,
  FOREIGN KEY (guide_team_member_id) REFERENCES team_members(id) ON DELETE SET NULL
);

CREATE TABLE IF NOT EXISTS booking_status_history (
  id TEXT PRIMARY KEY,
  booking_id TEXT NOT NULL,
  old_status TEXT,
  new_status TEXT NOT NULL,
  changed_by TEXT,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS booking_esims (
  id TEXT PRIMARY KEY,
  booking_id TEXT NOT NULL,
  traveler_position INTEGER,
  label TEXT NOT NULL DEFAULT 'Saudi Arabia eSIM',
  provider TEXT NOT NULL DEFAULT 'esim_access',
  provider_esim_id TEXT,
  iccid TEXT NOT NULL DEFAULT '',
  plan_name TEXT NOT NULL DEFAULT '',
  country_code TEXT NOT NULL DEFAULT 'SA',
  total_mb REAL NOT NULL DEFAULT 0,
  used_mb REAL NOT NULL DEFAULT 0,
  remaining_mb REAL NOT NULL DEFAULT 0,
  validity_days INTEGER,
  status TEXT NOT NULL DEFAULT 'ready',
  provider_status TEXT,
  provider_smdp_status TEXT,
  smdp_address TEXT NOT NULL DEFAULT '',
  activation_code TEXT NOT NULL DEFAULT '',
  lpa_string TEXT NOT NULL DEFAULT '',
  qr_code_url TEXT,
  activated_at TEXT,
  expires_at TEXT,
  last_usage_sync_at TEXT,
  usage_source TEXT NOT NULL DEFAULT 'pending',
  updated_by TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_pilgrim_trips_booking_number
ON pilgrim_trips(booking_number)
WHERE booking_number IS NOT NULL;

-- Isolated fixtures for existing Business identity and booking mutation contracts.
-- Not an automatic production schema migration.
CREATE TABLE IF NOT EXISTS iumrah_identity_confirmations (
  id TEXT PRIMARY KEY, booking_id TEXT NOT NULL UNIQUE,
  identity_fingerprint TEXT NOT NULL, first_name TEXT NOT NULL DEFAULT '',
  last_name TEXT NOT NULL DEFAULT '', passport_last4 TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL, verification_method TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS booking_mutation_lock_v3 (
  booking_id TEXT PRIMARY KEY, token TEXT NOT NULL, expires_at INTEGER NOT NULL
);
