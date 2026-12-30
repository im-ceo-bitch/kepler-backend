-- Master 02. Requires the existing business11-13 schema.

-- Extra responsibilities are bound to an invitation AND one accepted revision.
-- Legacy clients still see a read-only viewer. Changing membership cannot bring
-- an older responsibility back, even after another invitation to the same uid.
CREATE TABLE IF NOT EXISTS kb_team_duty (
 org TEXT NOT NULL REFERENCES kb_org(id),
 invitation_id TEXT NOT NULL,
 version INTEGER NOT NULL CHECK(version>1),
 duty TEXT NOT NULL CHECK(duty IN ('guide','cashier')),
 issuer TEXT NOT NULL REFERENCES kb_people(uid),
 PRIMARY KEY(org,invitation_id,version)
);
CREATE TABLE IF NOT EXISTS kb_team_owner_binding (
 org TEXT NOT NULL REFERENCES kb_org(id),
 invitation_id TEXT NOT NULL,
 email TEXT NOT NULL,
 PRIMARY KEY(org,invitation_id)
);
-- A pending invitation reserves its *next* revision. No grant is issued until
-- the member is present. For a role change, advance membership atomically here.
CREATE TRIGGER IF NOT EXISTS kb_team_apply_duty AFTER INSERT ON kb_team_duty
 BEGIN
  UPDATE kb_invitation SET role='viewer',version=version+1
   WHERE org=NEW.org AND id=NEW.invitation_id AND version=NEW.version-1
   AND revoked IS NULL AND member IS NOT NULL;
 END;
-- Both acceptance and a change of job pass through this one grant path.
-- Finance policy (who is allowed to collect) remains a separate owner choice.
CREATE TRIGGER IF NOT EXISTS kb_team_assign_cashier AFTER UPDATE OF member,version ON kb_invitation
 WHEN NEW.member IS NOT NULL AND NEW.revoked IS NULL AND NEW.role='viewer'
 AND NEW.version=OLD.version+1
 BEGIN
  INSERT INTO kb_fin_event(org,id,actor,kind,amount,target,note,witness,fingerprint)
   SELECT NEW.org,lower(hex(randomblob(4))||'-'||hex(randomblob(2))||'-4'||substr(hex(randomblob(2)),2)||'-8'||substr(hex(randomblob(2)),2)||'-'||hex(randomblob(6))),
    d.issuer,'grant',0,NEW.member,'Назначение кассира',NEW.id||':'||NEW.version,lower(hex(randomblob(32)))
   FROM kb_team_duty d JOIN kb_org o ON o.id=d.org AND o.owner=d.issuer
   WHERE d.org=NEW.org AND d.invitation_id=NEW.id AND d.version=NEW.version AND d.duty='cashier';
 END;
CREATE VIEW IF NOT EXISTS kb_team_access AS
 SELECT a.org,a.uid,a.role,a.cashier,
  CASE WHEN a.role='viewer' AND d.duty='guide' THEN 1 ELSE 0 END AS guide,
  a.witness,coalesce(i.version,0) AS version,i.id AS invitation_id,
  CASE WHEN a.witness IS NULL AND a.role='operator' THEN 1 ELSE 0 END AS pending
 FROM kb_fin_member_access a
 LEFT JOIN kb_invitation i ON i.org=a.org AND i.member=a.uid AND i.revoked IS NULL AND i.id||':'||i.version=a.witness
 LEFT JOIN kb_team_duty d ON d.org=i.org AND d.invitation_id=i.id AND d.version=i.version;
CREATE VIEW IF NOT EXISTS kb_team_invitation AS
 SELECT i.*,
  CASE WHEN i.member IS NULL AND i.role='viewer' THEN coalesce(d.duty,i.role)
       WHEN i.role='viewer' AND t.guide=1 THEN 'guide'
       WHEN i.role='viewer' AND t.cashier=1 THEN 'cashier'
       ELSE i.role END AS assignedRole,
  coalesce(t.cashier,0) AS cashierAssigned,
  coalesce((SELECT email_normalized FROM kb_people p JOIN iumrah_client_account_emails m
   ON m.pilgrim_id=p.pid AND m.verified_at IS NOT NULL WHERE p.uid=i.member LIMIT 1),NULL) AS memberEmail
 FROM kb_invitation i
 LEFT JOIN kb_team_access t ON t.org=i.org AND t.invitation_id=i.id AND t.version=i.version
 LEFT JOIN kb_team_duty d ON d.org=i.org AND d.invitation_id=i.id AND d.version=i.version+1
 WHERE i.revoked IS NULL;

-- A supplier and every signed original belong to one legal entity. Terms are
-- local records only. These tables cannot attest to supplier confirmation.
CREATE TABLE IF NOT EXISTS kb_partner(
 org TEXT NOT NULL REFERENCES kb_org(id), id TEXT NOT NULL,
 name TEXT NOT NULL CHECK(length(trim(name)) BETWEEN 1 AND 120),
 kind TEXT NOT NULL CHECK(kind IN ('flight','hotel','transfer','meal','guide','visa','ziyarat','other')),
 contact TEXT NOT NULL CHECK(length(contact)<=180),
 revision INTEGER NOT NULL CHECK(revision>0), archived INTEGER NOT NULL CHECK(archived IN (0,1)),
 author TEXT NOT NULL REFERENCES kb_people(uid), created INTEGER NOT NULL,
 editor TEXT NOT NULL REFERENCES kb_people(uid), changed INTEGER NOT NULL,
 PRIMARY KEY(org,id)
);
CREATE TABLE IF NOT EXISTS kb_partner_contract(
 org TEXT NOT NULL, id TEXT NOT NULL, partner TEXT NOT NULL,
 number TEXT NOT NULL CHECK(length(trim(number)) BETWEEN 1 AND 80),
 kind TEXT NOT NULL CHECK(kind IN ('price','quota','guarantee')),
 start_day INTEGER NOT NULL CHECK(start_day BETWEEN 0 AND 47846),
 end_day INTEGER NOT NULL CHECK(end_day BETWEEN start_day AND 47846),
 release_days INTEGER NOT NULL CHECK(release_days BETWEEN 0 AND 3650),
 payment_days INTEGER NOT NULL CHECK(payment_days BETWEEN 0 AND 3650),
 tariff_minor INTEGER NOT NULL CHECK(tariff_minor BETWEEN 1 AND 1000000000000),
 currency TEXT NOT NULL CHECK(currency IN ('USD','SAR','UZS','EUR')),
 unit TEXT NOT NULL CHECK(unit IN ('person','room_night','group')),
 quota INTEGER NOT NULL CHECK((quota=0 AND kind='price' AND release_days=0)
  OR (quota BETWEEN 1 AND 100000 AND kind IN ('quota','guarantee'))),
 revision INTEGER NOT NULL CHECK(revision>0), archived INTEGER NOT NULL CHECK(archived IN (0,1)),
 author TEXT NOT NULL REFERENCES kb_people(uid), created INTEGER NOT NULL,
 editor TEXT NOT NULL REFERENCES kb_people(uid), changed INTEGER NOT NULL,
 document TEXT NOT NULL CHECK(length(document) BETWEEN 64 AND 1700000 AND substr(document,1,3)='v2:'),
 PRIMARY KEY(org,id), FOREIGN KEY(org,partner) REFERENCES kb_partner(org,id)
);
CREATE INDEX IF NOT EXISTS kb_partner_rates ON kb_partner_contract(org,partner,archived,start_day,end_day);
CREATE TRIGGER IF NOT EXISTS kb_partner_keep_original
 BEFORE UPDATE OF document,partner,author,created,org,id ON kb_partner_contract
 BEGIN SELECT RAISE(ABORT,'PARTNER_ORIGINAL_IMMUTABLE'); END;
CREATE VIEW IF NOT EXISTS kb_partner_editor AS
 SELECT a.hash,a.device,a.org,a.uid FROM kb_native_access a
 WHERE a.role IN ('owner','admin') AND NOT EXISTS(
  SELECT 1 FROM kb_draft d WHERE d.org=a.org AND json_extract(d.payload,'$.ownerPending')=1
 );

-- An operating plan belongs to exactly one dated departure. Keeping a
-- separate revision allows status changes without invalidating draft sales.
CREATE TABLE IF NOT EXISTS kb_departure_ops(
 org TEXT NOT NULL, departure TEXT NOT NULL,
 kind TEXT NOT NULL DEFAULT 'departure' CHECK(kind='departure'),
 revision INTEGER NOT NULL CHECK(revision BETWEEN 1 AND 1000000000),
 plan_revision INTEGER NOT NULL CHECK(plan_revision>0),
 payload TEXT NOT NULL CHECK(json_valid(payload) AND length(CAST(payload AS BLOB))<=262144
     AND json_type(payload,'$.groups')='array' AND json_type(payload,'$.tasks')='array'
     AND json_array_length(payload,'$.groups') BETWEEN 1 AND 50
     AND json_array_length(payload,'$.tasks') BETWEEN 1 AND 100),
 editor TEXT NOT NULL REFERENCES kb_people(uid), changed INTEGER NOT NULL,
 PRIMARY KEY(org,departure),
 FOREIGN KEY(org,kind,departure) REFERENCES kb_planning(org,kind,id)
);
-- No contact, rates or notes enter the calendar index. Rebuilt atomically
-- with the source row. Only one person's totals are used in a staff response.
CREATE TABLE IF NOT EXISTS kb_departure_index(
 org TEXT NOT NULL, departure TEXT NOT NULL, uid TEXT NOT NULL REFERENCES kb_people(uid),
 token TEXT NOT NULL, total INTEGER NOT NULL, done INTEGER NOT NULL,
 PRIMARY KEY(org,departure,uid,token),
 FOREIGN KEY(org,departure) REFERENCES kb_departure_ops(org,departure) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS kb_departure_by_actor ON kb_departure_index(org,uid,token,departure);
CREATE VIEW IF NOT EXISTS kb_departure_counts AS
 SELECT b.org,b.departure,json_extract(t.value,'$.assigneeID') uid,
     json_extract(t.value,'$.memberToken') token,count(*) total,
     sum(json_extract(t.value,'$.status')='done') done
 FROM kb_departure_ops b,json_each(b.payload,'$.tasks') t
 GROUP BY b.org,b.departure,uid,token;
CREATE TRIGGER IF NOT EXISTS kb_departure_new AFTER INSERT ON kb_departure_ops
 BEGIN
   INSERT INTO kb_departure_index SELECT * FROM kb_departure_counts
    WHERE org=NEW.org AND departure=NEW.departure;
 END;
CREATE TRIGGER IF NOT EXISTS kb_departure_changed AFTER UPDATE OF payload ON kb_departure_ops
 BEGIN
   DELETE FROM kb_departure_index WHERE org=NEW.org AND departure=NEW.departure;
   INSERT INTO kb_departure_index SELECT * FROM kb_departure_counts
    WHERE org=NEW.org AND departure=NEW.departure;
 END;
-- Never restore assignments after another invitation, role change or cashier
-- re-grant. A pending custodian is not an owner. Tokens are only equality
-- witnesses, never credentials or authorization in their own right.
CREATE VIEW IF NOT EXISTS kb_departure_member AS
 SELECT m.org,m.uid,m.role,m.version,m.cashier,m.guide,
   m.role IN ('owner','admin') AND m.pending=0 AS manager,
   m.role||':'||m.pending||':'||coalesce(m.witness,'primary')||':'||
   m.guide||':'||m.cashier||':'||coalesce((SELECT e.seq FROM kb_fin_event e
       WHERE e.org=m.org AND e.target=m.uid AND e.kind IN ('grant','revoke')
       ORDER BY e.seq DESC LIMIT 1),0) AS token
 FROM kb_team_access m JOIN kb_people p ON p.uid=m.uid AND p.pid IS NOT NULL
 WHERE m.role IN ('owner','admin','operator') OR m.cashier=1 OR m.guide=1;
CREATE VIEW IF NOT EXISTS kb_departure_actor AS
 SELECT a.hash,a.device,m.* FROM kb_native_access a
 JOIN kb_departure_member m ON m.org=a.org AND m.uid=a.uid;
-- Existing planning PUT interprets a no-row RETURNING as PLAN_CHANGED.
-- Confirmed parties cannot silently move to another package/date or be
-- displaced by reducing capacity. Other dated copies remain independent.
CREATE TRIGGER IF NOT EXISTS kb_departure_reservation_fence BEFORE UPDATE OF payload ON kb_planning
 WHEN OLD.kind='departure' AND EXISTS(
    SELECT 1 FROM kb_active_sale s WHERE s.org=OLD.org AND s.group_id=OLD.id AND s.state='reserved'
    GROUP BY s.org,s.group_id
    HAVING sum(s.party)>coalesce(json_extract(NEW.payload,'$.maximum'),0)
      OR CAST((json_extract(NEW.payload,'$.startDate')+978318000)/86400 AS INTEGER)
         IS NOT CAST((json_extract(OLD.payload,'$.startDate')+978318000)/86400 AS INTEGER)
      OR CAST((json_extract(NEW.payload,'$.endDate')+978318000)/86400 AS INTEGER)
         IS NOT CAST((json_extract(OLD.payload,'$.endDate')+978318000)/86400 AS INTEGER)
      OR upper(json_extract(NEW.payload,'$.product.id')) IS NOT upper(json_extract(OLD.payload,'$.product.id')))
 BEGIN SELECT RAISE(IGNORE); END;
