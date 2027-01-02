-- Apply to the separate AI_DB database. A second run preserves the current state.
CREATE TABLE IF NOT EXISTS owner_config (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  revision INTEGER NOT NULL DEFAULT 0,
  sealed TEXT,
  binding TEXT,
  expires INTEGER,
  model TEXT,
  verified INTEGER,
  enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0,1)),
  CHECK (enabled=0 OR (verified IS NOT NULL AND model IS NOT NULL AND sealed IS NOT NULL))
);
INSERT OR IGNORE INTO owner_config(id) VALUES(1);

CREATE TABLE IF NOT EXISTS owner_flow (
  challenge TEXT PRIMARY KEY,
  browser TEXT NOT NULL,
  sealed TEXT NOT NULL,
  revision INTEGER NOT NULL,
  expires INTEGER NOT NULL
);

-- Only one browser can administer this pilot. The owner identity is pinned
-- after first verified login. Logout removes the session, never the subject.
CREATE TABLE IF NOT EXISTS owner_session (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  subject TEXT NOT NULL,
  binding TEXT NOT NULL,
  session_hash TEXT,
  expires INTEGER NOT NULL
);

-- Owner diagnostics only. Short-lived deduplication, no question or reply.
CREATE TABLE IF NOT EXISTS owner_questions (
  id TEXT PRIMARY KEY,
  started INTEGER NOT NULL,
  running INTEGER NOT NULL CHECK(running IN (0,1))
);
