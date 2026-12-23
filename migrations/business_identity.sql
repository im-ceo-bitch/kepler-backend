-- Business realm only. Never execute on the customer database. Internal table names retain Rust SQL compatibility.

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

CREATE TABLE IF NOT EXISTS iumrah_client_account_phones (
  pilgrim_id INTEGER PRIMARY KEY,
  phone_normalized TEXT NOT NULL UNIQUE,
  phone_display TEXT NOT NULL,
  verified_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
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

CREATE TABLE IF NOT EXISTS iumrah_client_apple_links (
  apple_subject TEXT PRIMARY KEY,
  pilgrim_id INTEGER NOT NULL UNIQUE,
  linked_at TEXT NOT NULL,
  last_used_at TEXT NOT NULL,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS iumrah_client_google_links (
  google_subject TEXT PRIMARY KEY,
  pilgrim_id INTEGER NOT NULL UNIQUE,
  linked_at TEXT NOT NULL,
  last_used_at TEXT NOT NULL,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS iumrah_client_account_emails (
  pilgrim_id INTEGER PRIMARY KEY,
  email_normalized TEXT NOT NULL UNIQUE,
  email_display TEXT NOT NULL,
  verified_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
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

CREATE TABLE IF NOT EXISTS iumrah_client_security_audit (
  id TEXT PRIMARY KEY,
  pilgrim_id INTEGER NOT NULL,
  event_type TEXT NOT NULL,
  actor_session_id TEXT,
  target_session_id TEXT,
  created_at TEXT NOT NULL,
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

CREATE INDEX IF NOT EXISTS idx_pilgrims_name ON pilgrims(last_name, first_name, display_name);

CREATE INDEX IF NOT EXISTS idx_pilgrims_last_trip ON pilgrims(last_trip_at DESC);

CREATE INDEX IF NOT EXISTS idx_iumrah_sessions_pilgrim ON iumrah_account_sessions(pilgrim_id, expires_at DESC);

CREATE INDEX IF NOT EXISTS idx_iumrah_sessions_expiry ON iumrah_account_sessions(expires_at);

CREATE INDEX IF NOT EXISTS idx_iumrah_client_account_phone_lookup
ON iumrah_client_account_phones(phone_normalized);

CREATE INDEX IF NOT EXISTS idx_iumrah_client_devices_account
ON iumrah_client_devices(pilgrim_id, last_seen_at DESC);

CREATE UNIQUE INDEX IF NOT EXISTS idx_iumrah_client_devices_primary
ON iumrah_client_devices(pilgrim_id)
WHERE is_primary=1 AND revoked_at IS NULL;

CREATE INDEX IF NOT EXISTS idx_iumrah_client_sessions_account
ON iumrah_client_session_bindings(pilgrim_id, last_seen_at DESC);

CREATE INDEX IF NOT EXISTS idx_iumrah_client_account_email_lookup
ON iumrah_client_account_emails(email_normalized);

CREATE INDEX IF NOT EXISTS idx_iumrah_client_email_challenge_lookup
ON iumrah_client_email_challenges(purpose,email_normalized,created_at DESC);

CREATE INDEX IF NOT EXISTS idx_iumrah_client_email_challenge_account
ON iumrah_client_email_challenges(pilgrim_id,created_at DESC);

CREATE INDEX IF NOT EXISTS idx_iumrah_client_security_audit_account
ON iumrah_client_security_audit(pilgrim_id, created_at DESC);

CREATE INDEX IF NOT EXISTS idx_iumrah_client_security_proofs_account
ON iumrah_client_security_proofs(pilgrim_id, expires_at DESC);

CREATE TABLE IF NOT EXISTS kb_identity_realm (realm TEXT PRIMARY KEY CHECK(realm='business-v1'));

INSERT OR IGNORE INTO kb_identity_realm(realm) VALUES('business-v1');
