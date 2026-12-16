-- Exact table definitions from Business bootstrap-v21.json; synthetic fixture use only.
CREATE TABLE IF NOT EXISTS "pilgrims" (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  first_name TEXT NOT NULL DEFAULT '',
  last_name TEXT NOT NULL DEFAULT '',
  display_name TEXT NOT NULL DEFAULT '',
  phone TEXT NOT NULL DEFAULT '',
  email TEXT NOT NULL DEFAULT '',
  telegram TEXT NOT NULL DEFAULT '',
  whatsapp TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  last_trip_at TEXT,
  total_trips INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS iumrah_accounts (
  pilgrim_id INTEGER PRIMARY KEY,
  password_salt TEXT NOT NULL,
  password_hash TEXT NOT NULL,
  password_iterations INTEGER NOT NULL DEFAULT 100000,
  activated_at TEXT NOT NULL,
  password_updated_at TEXT NOT NULL,
  failed_attempts INTEGER NOT NULL DEFAULT 0,
  locked_until TEXT,
  last_login_at TEXT,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS iumrah_account_sessions (
  token_hash TEXT PRIMARY KEY,
  pilgrim_id INTEGER NOT NULL,
  created_at TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  last_used_at TEXT NOT NULL,
  revoked_at TEXT,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS iumrah_client_devices (
  id TEXT PRIMARY KEY,
  pilgrim_id INTEGER NOT NULL,
  installation_id TEXT NOT NULL,
  secret_hash TEXT NOT NULL,
  name TEXT NOT NULL DEFAULT 'iPhone',
  model TEXT NOT NULL DEFAULT 'iPhone',
  platform TEXT NOT NULL DEFAULT 'iOS',
  os_version TEXT NOT NULL DEFAULT '',
  app_version TEXT NOT NULL DEFAULT '',
  locale TEXT NOT NULL DEFAULT '',
  is_primary INTEGER NOT NULL DEFAULT 0 CHECK (is_primary IN (0,1)),
  created_at TEXT NOT NULL,
  first_seen_at TEXT NOT NULL,
  last_seen_at TEXT NOT NULL,
  last_city TEXT NOT NULL DEFAULT '',
  last_region TEXT NOT NULL DEFAULT '',
  last_country TEXT NOT NULL DEFAULT '',
  revoked_at TEXT,
  UNIQUE (pilgrim_id, installation_id),
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS iumrah_client_session_bindings (
  session_id TEXT PRIMARY KEY,
  token_hash TEXT NOT NULL UNIQUE,
  pilgrim_id INTEGER NOT NULL,
  device_id TEXT,
  created_at TEXT NOT NULL,
  last_seen_at TEXT NOT NULL,
  last_city TEXT NOT NULL DEFAULT '',
  last_region TEXT NOT NULL DEFAULT '',
  last_country TEXT NOT NULL DEFAULT '',
  FOREIGN KEY (token_hash) REFERENCES iumrah_account_sessions(token_hash) ON DELETE CASCADE,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE,
  FOREIGN KEY (device_id) REFERENCES iumrah_client_devices(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS iumrah_client_account_emails (
  pilgrim_id INTEGER PRIMARY KEY,
  email_normalized TEXT NOT NULL UNIQUE,
  email_display TEXT NOT NULL,
  verified_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS iumrah_client_account_phones (
  pilgrim_id INTEGER PRIMARY KEY,
  phone_normalized TEXT NOT NULL UNIQUE,
  phone_display TEXT NOT NULL,
  verified_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS iumrah_client_security_audit (
  id TEXT PRIMARY KEY,
  pilgrim_id INTEGER NOT NULL,
  event_type TEXT NOT NULL,
  actor_session_id TEXT,
  target_session_id TEXT,
  created_at TEXT NOT NULL,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS iumrah_client_google_links (
  google_subject TEXT PRIMARY KEY,
  pilgrim_id INTEGER NOT NULL UNIQUE,
  linked_at TEXT NOT NULL,
  last_used_at TEXT NOT NULL,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS iumrah_client_apple_links (
  apple_subject TEXT PRIMARY KEY,
  pilgrim_id INTEGER NOT NULL UNIQUE,
  linked_at TEXT NOT NULL,
  last_used_at TEXT NOT NULL,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS iumrah_client_security_proofs (
  id TEXT PRIMARY KEY,
  proof_hash TEXT NOT NULL UNIQUE,
  pilgrim_id INTEGER NOT NULL,
  session_id TEXT NOT NULL,
  purpose TEXT NOT NULL DEFAULT 'contact_change'
    CHECK (purpose IN ('contact_change')),
  created_at TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  consumed_at TEXT,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS iumrah_client_email_challenges (
  id TEXT PRIMARY KEY,
  purpose TEXT NOT NULL CHECK (purpose IN ('verify_email','reset_password')),
  pilgrim_id INTEGER,
  email_normalized TEXT NOT NULL,
  email_display TEXT NOT NULL,
  code_salt TEXT NOT NULL,
  code_hash TEXT NOT NULL,
  code_iterations INTEGER NOT NULL DEFAULT 100000,
  attempts INTEGER NOT NULL DEFAULT 0,
  max_attempts INTEGER NOT NULL DEFAULT 5,
  expires_at TEXT NOT NULL,
  created_at TEXT NOT NULL,
  consumed_at TEXT,
  request_ip_hash TEXT NOT NULL DEFAULT '',
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);

-- Canonical SMS table from Package Engine schema-reference/0008 (fixture only).
CREATE TABLE IF NOT EXISTS iumrah_client_sms_challenges (
  id TEXT PRIMARY KEY,
  purpose TEXT NOT NULL CHECK (purpose IN ('verify_phone','activate_account','login_phone','register_phone')),
  pilgrim_id INTEGER NOT NULL,
  phone_normalized TEXT NOT NULL,
  phone_display TEXT NOT NULL,
  code_salt TEXT NOT NULL,
  code_hash TEXT NOT NULL,
  code_iterations INTEGER NOT NULL DEFAULT 100000,
  attempts INTEGER NOT NULL DEFAULT 0,
  max_attempts INTEGER NOT NULL DEFAULT 5,
  expires_at TEXT NOT NULL,
  created_at TEXT NOT NULL,
  consumed_at TEXT,
  request_ip_hash TEXT NOT NULL DEFAULT '',
  provider_sms_id TEXT,
  provider_request_id TEXT,
  provider_status TEXT,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_sms_challenge_lookup ON iumrah_client_sms_challenges(purpose, phone_normalized, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_sms_challenge_account ON iumrah_client_sms_challenges(pilgrim_id, created_at DESC);

-- Canonical bootstrap-v21 table; local fixture only.
CREATE TABLE IF NOT EXISTS "pilgrim_trips" (
  id TEXT PRIMARY KEY,
  booking_id TEXT NOT NULL UNIQUE,
  pilgrim_id INTEGER NOT NULL,
  status TEXT NOT NULL DEFAULT 'availability_check' CHECK (status IN (
    'availability_check','payment_pending','booking_confirmed',
    'ready_to_travel','in_trip','completed','cancelled'
  )),
  payment_status TEXT NOT NULL DEFAULT '',
  confirmation_number TEXT NOT NULL DEFAULT '',
  internal_notes TEXT NOT NULL DEFAULT '',
  start_date TEXT,
  end_date TEXT,
  booking_snapshot_json TEXT NOT NULL DEFAULT '{}',
  pricing_snapshot_json TEXT NOT NULL DEFAULT '{}',
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  completed_at TEXT, booking_number INTEGER, availability_started_at TEXT, availability_deadline_at TEXT, price_lock_started_at TEXT, price_lock_expires_at TEXT, payment_received_at TEXT, payment_confirmation_deadline_at TEXT, documents_started_at TEXT, documents_deadline_at TEXT,
  FOREIGN KEY (pilgrim_id) REFERENCES "pilgrims"(id) ON DELETE RESTRICT
);

-- Canonical bootstrap-v21 table; local fixture only.
CREATE TABLE IF NOT EXISTS iumrah_friends_gifts (
  id TEXT PRIMARY KEY,
  gift_token TEXT NOT NULL UNIQUE,
  referrer_pilgrim_id INTEGER NOT NULL,
  position INTEGER NOT NULL CHECK (position BETWEEN 1 AND 3),
  status TEXT NOT NULL DEFAULT 'available'
    CHECK (status IN ('available','redeemed')),
  redeemed_booking_id TEXT,
  created_at TEXT NOT NULL,
  redeemed_at TEXT,
  UNIQUE (referrer_pilgrim_id, position),
  FOREIGN KEY (referrer_pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);

-- Canonical bootstrap-v21 table; local fixture only.
CREATE TABLE IF NOT EXISTS iumrah_friends_redemptions (
  id TEXT PRIMARY KEY,
  gift_id TEXT NOT NULL UNIQUE,
  gift_token TEXT NOT NULL,
  referrer_pilgrim_id INTEGER NOT NULL,
  redeemer_pilgrim_id INTEGER NOT NULL,
  booking_id TEXT NOT NULL,
  identity_fingerprint TEXT NOT NULL,
  discount_usd REAL NOT NULL DEFAULT 100,
  reward_usd REAL NOT NULL DEFAULT 100,
  status TEXT NOT NULL DEFAULT 'pending'
    CHECK (status IN ('pending','earned','cancelled')),
  reward_status TEXT NOT NULL DEFAULT 'pending'
    CHECK (reward_status IN ('pending','earned','cancelled')),
  created_at TEXT NOT NULL,
  settled_at TEXT,
  FOREIGN KEY (gift_id) REFERENCES iumrah_friends_gifts(id) ON DELETE CASCADE,
  FOREIGN KEY (referrer_pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE,
  FOREIGN KEY (redeemer_pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);

-- Canonical bootstrap-v21 table; local fixture only.
CREATE TABLE IF NOT EXISTS iumrah_referral_codes (pilgrim_id INTEGER PRIMARY KEY REFERENCES pilgrims(id) ON DELETE CASCADE, code TEXT NOT NULL UNIQUE, created_at TEXT NOT NULL);

-- Canonical bootstrap-v21 table; local fixture only.
CREATE TABLE IF NOT EXISTS iumrah_referrals (invitee_id INTEGER PRIMARY KEY REFERENCES pilgrims(id) ON DELETE CASCADE, referrer_id INTEGER NOT NULL REFERENCES pilgrims(id) ON DELETE CASCADE, created_at TEXT NOT NULL, reward_usd INTEGER NOT NULL DEFAULT 100 CHECK(reward_usd > 0), CHECK(invitee_id<>referrer_id));

CREATE TABLE IF NOT EXISTS iumrah_client_apple_assertions (
  token_hash TEXT PRIMARY KEY,
  used_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_apple_assertions_used
ON iumrah_client_apple_assertions(used_at);

CREATE TABLE IF NOT EXISTS iumrah_client_google_assertions (
  token_hash TEXT PRIMARY KEY,
  used_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_google_assertions_used
ON iumrah_client_google_assertions(used_at);
