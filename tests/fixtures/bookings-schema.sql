-- Exact table definitions from Business bootstrap-v21.json; synthetic fixture use only.
CREATE TABLE IF NOT EXISTS staff_recovery_state (
 id INTEGER PRIMARY KEY CHECK(id=1), credential_version INTEGER NOT NULL DEFAULT 0,
 password_salt TEXT, password_hash TEXT, challenge_id TEXT, code_hash TEXT,
 expires_at INTEGER NOT NULL DEFAULT 0, attempts INTEGER NOT NULL DEFAULT 0,
 sent_at INTEGER NOT NULL DEFAULT 0, window_start INTEGER NOT NULL DEFAULT 0,
 window_count INTEGER NOT NULL DEFAULT 0
);
