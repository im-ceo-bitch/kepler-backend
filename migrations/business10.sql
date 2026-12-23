-- Additive migration for the native independent company onboarding scope.
-- Prerequisites: canonical personal account tables, business02.sql, business09.sql.
-- No replacement of org/member/plan data and no expansion of the commercial fixture.
CREATE TABLE IF NOT EXISTS kb_company_verification(
 org TEXT PRIMARY KEY REFERENCES kb_org(id),
 status TEXT NOT NULL DEFAULT 'unverified' CHECK(status IN ('unverified','under_review','verified','rejected')),
 updated_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE TABLE IF NOT EXISTS kb_native_auth_rate(
 key TEXT PRIMARY KEY, window_s INTEGER NOT NULL, hits INTEGER NOT NULL CHECK(hits>0)
);
CREATE INDEX IF NOT EXISTS kb_native_auth_rate_window ON kb_native_auth_rate(window_s);
-- Device proof is an internal lookup key, never returned to the client. It combines
-- the installation with the *hashed* secret. A session may have only one binding.
CREATE VIEW IF NOT EXISTS kb_native_session AS
 SELECT s.token_hash AS hash,s.pilgrim_id AS pid,
 d.installation_id||':'||d.secret_hash AS device,unixepoch(s.expires_at) AS until_s,
 a.locked_until AS locked_until
 FROM iumrah_account_sessions s
 JOIN iumrah_accounts a ON a.pilgrim_id=s.pilgrim_id
 JOIN iumrah_client_session_bindings b ON b.token_hash=s.token_hash AND b.pilgrim_id=s.pilgrim_id
 JOIN iumrah_client_devices d ON d.id=b.device_id AND d.pilgrim_id=b.pilgrim_id
 WHERE s.revoked_at IS NULL AND unixepoch(s.expires_at)>unixepoch() AND d.revoked_at IS NULL;
CREATE VIEW IF NOT EXISTS kb_native_identity AS
 SELECT s.hash,s.pid,s.device,s.until_s,m.email_normalized AS email
 FROM kb_native_session s JOIN iumrah_client_account_emails m ON m.pilgrim_id=s.pid
 WHERE m.verified_at IS NOT NULL AND length(trim(m.verified_at))>0
 AND (s.locked_until IS NULL OR unixepoch(s.locked_until)<=unixepoch());
CREATE VIEW IF NOT EXISTS kb_native_actor AS
 SELECT a.*,p.uid FROM kb_native_identity a JOIN kb_people p ON p.pid=a.pid;
CREATE VIEW IF NOT EXISTS kb_native_access AS
 SELECT a.hash,a.device,a.uid,a.email,o.id AS org,'owner' AS role
 FROM kb_native_actor a JOIN kb_org o ON o.owner=a.uid WHERE o.legal!='suspended'
 UNION ALL SELECT a.hash,a.device,a.uid,a.email,i.org,i.role
 FROM kb_native_actor a JOIN kb_invitation i ON i.member=a.uid AND i.revoked IS NULL
 JOIN kb_org o ON o.id=i.org WHERE o.legal!='suspended';
CREATE VIEW IF NOT EXISTS kb_native_org_status AS
 SELECT o.id,coalesce(v.status,CASE WHEN o.legal='verified' THEN 'verified' ELSE 'unverified' END) AS verification
 FROM kb_org o LEFT JOIN kb_company_verification v ON v.org=o.id;
-- Existing legacy "suspended" remains an independent safety restriction. Legal
-- review states themselves NEVER appear in access predicates.
-- A material profile edit invalidates any previous review result. This is
-- atomic with the org/profile update and cannot be overridden by client input.
CREATE TRIGGER IF NOT EXISTS kb_reset_review_org AFTER UPDATE OF name,slug ON kb_org
 WHEN OLD.name<>NEW.name OR OLD.slug<>NEW.slug
 BEGIN
  INSERT INTO kb_company_verification(org,status,updated_at) VALUES(NEW.id,'unverified',unixepoch())
  ON CONFLICT(org) DO UPDATE SET status='unverified',updated_at=unixepoch();
  UPDATE kb_org SET legal='unverified' WHERE id=NEW.id AND legal='verified';
 END;
CREATE TRIGGER IF NOT EXISTS kb_reset_review_draft_update AFTER UPDATE OF payload ON kb_draft
 WHEN json_extract(OLD.payload,'$.legalName') IS NOT json_extract(NEW.payload,'$.legalName')
 OR json_extract(OLD.payload,'$.country') IS NOT json_extract(NEW.payload,'$.country')
 OR json_extract(OLD.payload,'$.name') IS NOT json_extract(NEW.payload,'$.name')
 OR json_extract(OLD.payload,'$.slug') IS NOT json_extract(NEW.payload,'$.slug')
 BEGIN
  INSERT INTO kb_company_verification(org,status,updated_at) VALUES(NEW.org,'unverified',unixepoch())
  ON CONFLICT(org) DO UPDATE SET status='unverified',updated_at=unixepoch();
  UPDATE kb_org SET legal='unverified' WHERE id=NEW.org AND legal='verified';
 END;
CREATE TRIGGER IF NOT EXISTS kb_reset_review_draft_insert AFTER INSERT ON kb_draft
 WHEN EXISTS(SELECT 1 FROM kb_native_org_status WHERE id=NEW.org AND verification!='unverified')
 BEGIN
  INSERT INTO kb_company_verification(org,status,updated_at) VALUES(NEW.org,'unverified',unixepoch())
  ON CONFLICT(org) DO UPDATE SET status='unverified',updated_at=unixepoch();
  UPDATE kb_org SET legal='unverified' WHERE id=NEW.org AND legal='verified';
 END;
