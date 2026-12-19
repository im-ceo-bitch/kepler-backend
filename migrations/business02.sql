-- Local HOTELS_DB, alongside the existing personal account tables.
CREATE TABLE IF NOT EXISTS kb_people(
 uid TEXT PRIMARY KEY, pid INTEGER UNIQUE NOT NULL REFERENCES pilgrims(id) ON DELETE RESTRICT
);
CREATE TABLE IF NOT EXISTS kb_elevation(
 hash TEXT PRIMARY KEY, uid TEXT NOT NULL REFERENCES kb_people(uid), device TEXT NOT NULL,
 email TEXT NOT NULL, changed TEXT NOT NULL, until_s INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS kb_attempt(
 hash TEXT PRIMARY KEY, window_s INTEGER NOT NULL, hits INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS kb_org(
 id TEXT PRIMARY KEY, owner TEXT NOT NULL REFERENCES kb_people(uid), request_key TEXT NOT NULL,
 initial_hash TEXT NOT NULL, name TEXT NOT NULL, slug TEXT NOT NULL UNIQUE COLLATE NOCASE,
 version INTEGER NOT NULL DEFAULT 1, legal TEXT NOT NULL DEFAULT 'unverified' CHECK(legal IN ('unverified','verified','suspended')),
 UNIQUE(owner,request_key)
);
CREATE TABLE IF NOT EXISTS kb_invitation(
 id TEXT PRIMARY KEY, org TEXT NOT NULL REFERENCES kb_org(id), recipient TEXT NOT NULL,
 digest TEXT UNIQUE NOT NULL, role TEXT NOT NULL CHECK(role IN ('admin','operator','viewer')),
 expiry INTEGER NOT NULL, member TEXT REFERENCES kb_people(uid), revoked INTEGER, version INTEGER NOT NULL DEFAULT 1
);
CREATE UNIQUE INDEX IF NOT EXISTS kb_one_member ON kb_invitation(org,member) WHERE member IS NOT NULL AND revoked IS NULL;
CREATE UNIQUE INDEX IF NOT EXISTS kb_one_offer ON kb_invitation(org,recipient) WHERE member IS NULL AND revoked IS NULL;
CREATE VIEW IF NOT EXISTS kb_actor AS
 SELECT e.hash,e.uid,e.email,e.device,e.until_s FROM kb_elevation e
 JOIN kb_people p ON p.uid=e.uid
 JOIN iumrah_account_sessions s ON s.token_hash=e.hash AND s.pilgrim_id=p.pid
 JOIN iumrah_client_session_bindings b ON b.token_hash=s.token_hash AND b.pilgrim_id=p.pid AND b.device_id=e.device
 JOIN iumrah_client_devices d ON d.id=e.device AND d.pilgrim_id=p.pid
 JOIN iumrah_client_account_emails m ON m.pilgrim_id=p.pid AND m.email_normalized=e.email AND m.verified_at IS NOT NULL
 JOIN iumrah_accounts a ON a.pilgrim_id=p.pid AND a.password_updated_at=e.changed
 WHERE e.until_s>unixepoch() AND s.revoked_at IS NULL AND unixepoch(s.expires_at)>unixepoch()
 AND d.revoked_at IS NULL AND d.is_primary=1 AND (a.locked_until IS NULL OR unixepoch(a.locked_until)<=unixepoch());
CREATE VIEW IF NOT EXISTS kb_access AS
 SELECT a.hash,o.id org,'owner' role FROM kb_actor a JOIN kb_org o ON o.owner=a.uid
 UNION ALL SELECT a.hash,i.org,i.role FROM kb_actor a JOIN kb_invitation i ON i.member=a.uid WHERE i.revoked IS NULL;
CREATE TABLE IF NOT EXISTS kb_draft(
 org TEXT PRIMARY KEY REFERENCES kb_org(id), payload TEXT NOT NULL, version INTEGER NOT NULL
);
