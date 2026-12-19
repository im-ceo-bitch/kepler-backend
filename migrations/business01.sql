-- BOOKINGs_DB only, applied after staff_recovery_state. No shared production bindings.
CREATE TABLE IF NOT EXISTS kb_device(
 id TEXT PRIMARY KEY, owner TEXT NOT NULL, installation TEXT NOT NULL,
 proof TEXT NOT NULL, main INTEGER NOT NULL CHECK(main IN (0,1)),
 trusted INTEGER NOT NULL CHECK(trusted IN (0,1)), UNIQUE(owner,installation)
);
CREATE UNIQUE INDEX IF NOT EXISTS kb_primary ON kb_device(owner) WHERE main=1;
CREATE TABLE IF NOT EXISTS kb_grant(
 cookie_hash TEXT PRIMARY KEY, owner TEXT NOT NULL, version INTEGER NOT NULL,
 issued INTEGER NOT NULL, expires INTEGER NOT NULL, revoked INTEGER,
 sid TEXT UNIQUE, device TEXT REFERENCES kb_device(id), token_hash TEXT UNIQUE,
 info TEXT, created INTEGER, seen INTEGER, CHECK(expires>issued AND expires-issued<=604800)
);
CREATE INDEX IF NOT EXISTS kb_history ON kb_grant(owner,created DESC);
CREATE INDEX IF NOT EXISTS kb_device_sessions ON kb_grant(device,revoked);
CREATE VIEW IF NOT EXISTS kb_live AS
 SELECT * FROM kb_grant WHERE revoked IS NULL AND expires>unixepoch()
 AND version=coalesce((SELECT credential_version FROM staff_recovery_state WHERE id=1),0);
