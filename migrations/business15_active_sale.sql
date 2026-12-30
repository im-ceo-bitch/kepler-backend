-- An employee-private watermark for active sales on all of their devices.
-- The feed deliberately contains no names, contact fields or passport data.
CREATE TABLE IF NOT EXISTS kb_sale_clock(
 org TEXT NOT NULL REFERENCES kb_org(id),
 actor TEXT NOT NULL REFERENCES kb_people(uid),
 revision INTEGER NOT NULL CHECK(revision>=1),
 PRIMARY KEY(org,actor)
);
CREATE TRIGGER IF NOT EXISTS kb_sale_tick_insert AFTER INSERT ON kb_active_sale
 BEGIN
 INSERT INTO kb_sale_clock(org,actor,revision) VALUES(NEW.org,NEW.actor,1)
  ON CONFLICT(org,actor) DO UPDATE SET revision=revision+1;
 END;
CREATE TRIGGER IF NOT EXISTS kb_sale_tick_revision AFTER UPDATE OF revision ON kb_active_sale
 WHEN OLD.revision<>NEW.revision
 BEGIN
 INSERT INTO kb_sale_clock(org,actor,revision) VALUES(NEW.org,NEW.actor,1)
  ON CONFLICT(org,actor) DO UPDATE SET revision=revision+1;
 END;
CREATE TRIGGER IF NOT EXISTS kb_sale_tick_delete AFTER DELETE ON kb_active_sale
 BEGIN
 INSERT INTO kb_sale_clock(org,actor,revision) VALUES(OLD.org,OLD.actor,1)
  ON CONFLICT(org,actor) DO UPDATE SET revision=revision+1;
 END;
CREATE INDEX IF NOT EXISTS kb_sale_client_order ON kb_active_sale(org,actor,changed DESC,id);

-- A sale can occupy seats either as a draft with an unexpired hold or as
-- a confirmed reservation. Old drafts have no implicit claim on inventory.
-- The only clock used for admission and expiration is the database clock.
CREATE TABLE IF NOT EXISTS kb_sale_hold(
 org TEXT NOT NULL, sale TEXT NOT NULL, until_s INTEGER NOT NULL,
 basis INTEGER NOT NULL CHECK(basis >= 0),
 PRIMARY KEY(org,sale),
 FOREIGN KEY(org,sale) REFERENCES kb_active_sale(org,id) ON DELETE CASCADE
);
CREATE VIEW IF NOT EXISTS kb_open_hold AS
 SELECT s.org,s.id AS sale,s.group_id,s.group_revision,s.party,h.until_s
 FROM kb_active_sale s JOIN kb_sale_hold h ON h.org=s.org AND h.sale=s.id
 WHERE s.state='draft' AND h.until_s>unixepoch();

-- Counts come from the departure and the reservations themselves. Never
-- persist client estimates or turn expired holds into durable counters.
CREATE VIEW IF NOT EXISTS kb_sale_inventory AS
 SELECT p.org,p.id AS groupID,p.revision AS groupRevision,
    json_extract(p.payload,'$.maximum') AS capacity,
    coalesce((SELECT sum(s.party) FROM kb_active_sale s
       WHERE s.org=p.org AND s.group_id=p.id AND s.state='reserved'),0) AS reserved,
    coalesce((SELECT sum(h.party) FROM kb_open_hold h
       WHERE h.org=p.org AND h.group_id=p.id AND h.group_revision=p.revision),0) AS held,
    unixepoch() AS now,
    min(
       CAST((json_extract(p.payload,'$.salesDeadline')+978318000)/86400 AS INTEGER),
       CAST((json_extract(p.payload,'$.startDate')+978318000)/86400 AS INTEGER)
    ) AS lastDay,
    json_extract(p.payload,'$.archived')=0 AND json_extract(p.payload,'$.directSales')=1
       AND json_extract(p.payload,'$.product.currency')='USD' AS enabled
 FROM kb_planning p WHERE p.kind='departure'
    AND json_type(p.payload,'$.maximum')='integer'
    AND json_extract(p.payload,'$.maximum') BETWEEN 1 AND 1000;

-- New sale and hold share one INSERT. RAISE(IGNORE) leaves no orphan draft;
-- the caller re-reads its stable id and may safely reconcile a lost receipt.
CREATE TRIGGER IF NOT EXISTS kb_sale_hold_admit BEFORE INSERT ON kb_active_sale
 WHEN NEW.state='draft' AND NOT EXISTS(
    SELECT 1 FROM kb_sale_inventory i
    WHERE i.org=NEW.org AND i.groupID=NEW.group_id AND i.groupRevision=NEW.group_revision
      AND i.capacity=NEW.capacity AND i.enabled=1
      AND i.lastDay>=CAST((i.now+10800)/86400 AS INTEGER)
      AND NEW.party+i.reserved+i.held<=i.capacity
 )
 BEGIN SELECT RAISE(IGNORE); END;
CREATE TRIGGER IF NOT EXISTS kb_sale_hold_create AFTER INSERT ON kb_active_sale
 WHEN NEW.state='draft'
 BEGIN
   INSERT INTO kb_sale_hold(org,sale,until_s,basis)
   VALUES(NEW.org,NEW.id,min(unixepoch()+900,(min(NEW.start_day,NEW.deadline_day)+1)*86400-10800),0);
 END;

-- Expiration never removes the verified forms. Explicit acquisition after
-- expiry, or renewal, changes the revision once for other devices to observe.
CREATE TRIGGER IF NOT EXISTS kb_sale_hold_reacquire AFTER INSERT ON kb_sale_hold
 WHEN NEW.basis>0
 BEGIN
    UPDATE kb_active_sale SET revision=revision+1,changed=unixepoch()
      WHERE org=NEW.org AND id=NEW.sale AND revision=NEW.basis AND state='draft';
 END;
CREATE TRIGGER IF NOT EXISTS kb_sale_hold_renew AFTER UPDATE OF basis ON kb_sale_hold
 WHEN NEW.basis>0
 BEGIN
    UPDATE kb_active_sale SET revision=revision+1,changed=unixepoch()
      WHERE org=NEW.org AND id=NEW.sale AND revision=NEW.basis AND state='draft';
 END;

-- Existing RESERVE SQL also checks the caller, fields and revision. This
-- additional check prevents a late confirm from stealing another draft's hold.
CREATE TRIGGER IF NOT EXISTS kb_sale_hold_reserve BEFORE UPDATE OF state ON kb_active_sale
 WHEN OLD.state='draft' AND NEW.state='reserved' AND NOT EXISTS(
    SELECT 1 FROM kb_sale_inventory i JOIN kb_open_hold h
      ON h.org=i.org AND h.group_id=i.groupID AND h.group_revision=i.groupRevision
    WHERE i.org=NEW.org AND i.groupID=NEW.group_id AND i.groupRevision=NEW.group_revision
      AND h.sale=NEW.id AND h.party=NEW.party AND i.capacity=NEW.capacity AND i.enabled=1
      AND i.lastDay>=CAST((i.now+10800)/86400 AS INTEGER)
      AND i.reserved+i.held<=i.capacity
 )
 BEGIN SELECT RAISE(IGNORE); END;
CREATE TRIGGER IF NOT EXISTS kb_sale_hold_finish AFTER UPDATE OF state ON kb_active_sale
 WHEN NEW.state<>'draft'
 BEGIN DELETE FROM kb_sale_hold WHERE org=NEW.org AND sale=NEW.id; END;

-- A new departure revision would invalidate the current price, dates and
-- capacity. The separate operational plan can still be edited independently.
CREATE TRIGGER IF NOT EXISTS kb_sale_hold_departure BEFORE UPDATE OF payload,revision ON kb_planning
 WHEN OLD.kind='departure' AND EXISTS(
   SELECT 1 FROM kb_open_hold h WHERE h.org=OLD.org AND h.group_id=OLD.id
     AND h.group_revision=OLD.revision
 )
 BEGIN SELECT RAISE(IGNORE); END;
CREATE TRIGGER IF NOT EXISTS kb_sale_hold_delete_departure BEFORE DELETE ON kb_planning
 WHEN OLD.kind='departure' AND (
    EXISTS(SELECT 1 FROM kb_open_hold h WHERE h.org=OLD.org AND h.group_id=OLD.id)
    OR EXISTS(SELECT 1 FROM kb_active_sale s WHERE s.org=OLD.org AND s.group_id=OLD.id AND s.state='reserved')
 )
 BEGIN SELECT RAISE(IGNORE); END;

-- No passport values, images, hashes of identity data or contact information in this log.
-- The owning employee is identified by the immutable active-sale actor. All timestamps
-- are server seconds. Revision identifies the exact manually verified traveler row.
CREATE TABLE IF NOT EXISTS kb_scan_event (
 org TEXT NOT NULL, sale TEXT NOT NULL, slot INTEGER NOT NULL CHECK(slot BETWEEN 1 AND 20),
 revision INTEGER NOT NULL CHECK(revision>0),
 kind TEXT NOT NULL CHECK(kind IN ('verified','quarantined','withdrawn','expired','cancelled')),
 method TEXT NOT NULL CHECK(method IN ('manual','pdf','jpeg','legacy','erase')),
 recorded INTEGER NOT NULL DEFAULT (unixepoch()), days INTEGER NOT NULL DEFAULT 0,
 policy INTEGER NOT NULL DEFAULT 1 CHECK(policy=1),
 PRIMARY KEY(org,sale,slot,revision,kind),
 FOREIGN KEY(org,sale) REFERENCES kb_active_sale(org,id),
 CHECK((kind='verified' AND method IN ('pdf','jpeg') AND days IN (7,30,90))
    OR (kind='verified' AND method='manual' AND days=0)
    OR (kind='quarantined' AND method='legacy' AND days=30)
    OR (kind IN ('withdrawn','expired','cancelled') AND method='erase' AND days=0))
);
CREATE TRIGGER IF NOT EXISTS kb_scan_audit_no_edit BEFORE UPDATE ON kb_scan_event
 BEGIN SELECT RAISE(ABORT,'IMMUTABLE_SCAN_EVENT'); END;
CREATE TRIGGER IF NOT EXISTS kb_scan_audit_no_delete BEFORE DELETE ON kb_scan_event
 BEGIN SELECT RAISE(ABORT,'IMMUTABLE_SCAN_EVENT'); END;

-- One deadline for the entire version set. Adding a page cannot keep an old scan longer.
CREATE TABLE IF NOT EXISTS kb_scan_lease (
 org TEXT NOT NULL, sale TEXT NOT NULL, slot INTEGER NOT NULL, expires INTEGER NOT NULL,
 quarantined INTEGER NOT NULL CHECK(quarantined IN (0,1)),
 PRIMARY KEY(org,sale,slot),
 FOREIGN KEY(org,sale,slot) REFERENCES kb_active_traveler(org,sale,slot) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS kb_scan_expiry ON kb_scan_lease(expires,org,sale,slot);
CREATE TRIGGER IF NOT EXISTS kb_scan_grant AFTER INSERT ON kb_scan_event
 WHEN NEW.kind IN ('verified','quarantined') AND NEW.days>0
 BEGIN
  INSERT INTO kb_scan_lease(org,sale,slot,expires,quarantined)
   VALUES(NEW.org,NEW.sale,NEW.slot,NEW.recorded+NEW.days*86400,NEW.kind='quarantined')
  ON CONFLICT(org,sale,slot) DO UPDATE SET expires=min(kb_scan_lease.expires,excluded.expires);
 END;

-- One atomic deletion per traveler. The existing JPEG update trigger bumps the parent
-- revision; when only PDFs exist the parent gets the equivalent update explicitly.
CREATE TRIGGER IF NOT EXISTS kb_scan_erase AFTER INSERT ON kb_scan_event
 WHEN NEW.kind IN ('expired','withdrawn')
 BEGIN
  DELETE FROM kb_active_pdf WHERE org=NEW.org AND sale=NEW.sale AND slot=NEW.slot;
  DELETE FROM kb_scan_lease WHERE org=NEW.org AND sale=NEW.sale AND slot=NEW.slot;
  UPDATE kb_active_sale SET revision=revision+1,changed=unixepoch()
   WHERE org=NEW.org AND id=NEW.sale AND NOT EXISTS (
    SELECT 1 FROM kb_active_traveler t WHERE t.org=NEW.org AND t.sale=NEW.sale
     AND t.slot=NEW.slot AND t.document IS NOT NULL);
  UPDATE kb_active_traveler SET document=NULL
   WHERE org=NEW.org AND sale=NEW.sale AND slot=NEW.slot AND document IS NOT NULL;
 END;
CREATE TRIGGER IF NOT EXISTS kb_scan_cancel BEFORE UPDATE OF state ON kb_active_sale
 WHEN NEW.state='cancelled' AND OLD.state='draft'
 BEGIN
  INSERT INTO kb_scan_event(org,sale,slot,revision,kind,method)
   SELECT t.org,t.sale,t.slot,NEW.revision,'cancelled','erase'
   FROM kb_active_traveler t WHERE t.org=NEW.org AND t.sale=NEW.id
    AND (t.document IS NOT NULL OR EXISTS(
     SELECT 1 FROM kb_active_pdf p WHERE p.org=t.org AND p.sale=t.sale AND p.slot=t.slot));
  DELETE FROM kb_scan_lease WHERE org=NEW.org AND sale=NEW.id;
 END;

-- Absence of evidence for legacy scans never implies consent to read. They remain
-- unavailable immediately, including before a cleanup worker first indexes them.
CREATE VIEW IF NOT EXISTS kb_scan_presence AS
 SELECT t.org,t.sale,t.slot,t.revision,t.data,t.document IS NOT NULL AS jpeg,
        (SELECT max(p.version) FROM kb_active_pdf p
          WHERE p.org=t.org AND p.sale=t.sale AND p.slot=t.slot) AS latest,
        l.expires,l.quarantined,(l.quarantined=0 AND l.expires>unixepoch()) AS readable,
        (SELECT e.recorded FROM kb_scan_event e
          WHERE e.org=t.org AND e.sale=t.sale AND e.slot=t.slot
           AND e.revision=t.revision AND e.kind='verified') AS verified
 FROM kb_active_traveler t
 LEFT JOIN kb_scan_lease l ON l.org=t.org AND l.sale=t.sale AND l.slot=t.slot;

-- Staff attestation against the official paperwork, not a remote confirmation.
-- Document numbers and payment references are stored as sealed, sale-bound values.
CREATE TABLE IF NOT EXISTS kb_sale_portal (
 org TEXT NOT NULL, sale TEXT NOT NULL, actor TEXT NOT NULL,
 scope TEXT NOT NULL CHECK(scope IN ('uz','other')),
 version INTEGER NOT NULL CHECK(version>0), valid INTEGER NOT NULL CHECK(valid IN(0,1)),
 evidence TEXT NOT NULL, invoice_key TEXT,
 amount INTEGER NOT NULL CHECK(amount>0), checked INTEGER NOT NULL,
 PRIMARY KEY(org,sale), FOREIGN KEY(org,sale,actor) REFERENCES kb_active_sale(org,id,actor),
 CHECK((scope='uz' AND invoice_key IS NOT NULL AND length(invoice_key)=64 AND length(evidence)>20)
     OR (scope='other' AND invoice_key IS NULL AND evidence=''))
);
CREATE UNIQUE INDEX IF NOT EXISTS kb_portal_invoice ON kb_sale_portal(org,invoice_key);
CREATE TABLE IF NOT EXISTS kb_sale_portal_payment (
 org TEXT NOT NULL, sale TEXT NOT NULL, actor TEXT NOT NULL,
 version INTEGER NOT NULL, last_entry INTEGER NOT NULL, amount INTEGER NOT NULL CHECK(amount>0),
 evidence TEXT NOT NULL CHECK(length(evidence)>20), checked INTEGER NOT NULL,
 PRIMARY KEY(org,sale,version,last_entry), FOREIGN KEY(org,sale,actor) REFERENCES kb_active_sale(org,id,actor)
);
-- Keep an Uzbek sale in scope when the company profile is changed later.
CREATE TABLE IF NOT EXISTS kb_sale_portal_uz (
 org TEXT NOT NULL, sale TEXT NOT NULL, PRIMARY KEY(org,sale),
 FOREIGN KEY(org,sale) REFERENCES kb_active_sale(org,id)
);
CREATE VIEW IF NOT EXISTS kb_portal_country AS
 SELECT org,name,CASE
  WHEN name GLOB 'UZBEK*' OR name IN ('UZ','UZB','860') OR name GLOB 'O*ZBEK*'
   OR name GLOB '*[Уу]збек*' OR name GLOB '*УЗБЕК*' OR name GLOB '*[Ўў]збек*' OR name GLOB '*ЎЗБЕК*'
   OR name GLOB '*UZBEKISTAN*' THEN 'uz'
  WHEN name GLOB '[A-Z][A-Z]' THEN 'other'
  ELSE 'unknown' END AS region
 FROM (SELECT org,CASE WHEN json_valid(payload) THEN upper(trim(json_extract(payload,'$.country'))) END AS name
       FROM kb_draft);

-- Schema-only migration. Older sales inherit the current profile until the
-- profile can change. Capture the OLD region in the same write first.
CREATE TRIGGER IF NOT EXISTS kb_portal_legacy_pin BEFORE UPDATE OF payload ON kb_draft
 WHEN EXISTS(SELECT 1 FROM kb_portal_country WHERE org=OLD.org AND region='uz')
 BEGIN
  INSERT INTO kb_sale_portal_uz(org,sale)
   SELECT org,id FROM kb_active_sale WHERE org=OLD.org AND state IN ('draft','reserved')
   ON CONFLICT(org,sale) DO NOTHING;
 END;
CREATE TRIGGER IF NOT EXISTS kb_portal_legacy_delete BEFORE DELETE ON kb_draft
 WHEN EXISTS(SELECT 1 FROM kb_portal_country WHERE org=OLD.org AND region='uz')
 BEGIN
  INSERT INTO kb_sale_portal_uz(org,sale)
   SELECT org,id FROM kb_active_sale WHERE org=OLD.org AND state IN ('draft','reserved')
   ON CONFLICT(org,sale) DO NOTHING;
 END;
CREATE TRIGGER IF NOT EXISTS kb_portal_pin_sale AFTER INSERT ON kb_active_sale
 WHEN EXISTS(SELECT 1 FROM kb_portal_country WHERE org=NEW.org AND region='uz')
 BEGIN
  INSERT OR IGNORE INTO kb_sale_portal_uz(org,sale) VALUES(NEW.org,NEW.id);
 END;
-- Only the country can change the rule. Brand edits must not invalidate open editors.
CREATE TRIGGER IF NOT EXISTS kb_portal_pin_region AFTER UPDATE OF payload ON kb_draft
 WHEN coalesce(CASE WHEN json_valid(OLD.payload) THEN upper(trim(json_extract(OLD.payload,'$.country'))) END,'')
      <> coalesce((SELECT name FROM kb_portal_country WHERE org=NEW.org),'')
 BEGIN
  UPDATE kb_active_sale SET revision=revision+1,changed=unixepoch()
   WHERE org=NEW.org AND state IN ('draft','reserved')
   AND NOT EXISTS(SELECT 1 FROM kb_sale_portal_uz z WHERE z.org=NEW.org AND z.sale=kb_active_sale.id);
  INSERT INTO kb_sale_portal_uz(org,sale)
   SELECT s.org,s.id FROM kb_active_sale s JOIN kb_portal_country c ON c.org=s.org
   WHERE s.org=NEW.org AND s.state IN ('draft','reserved') AND c.region='uz'
   ON CONFLICT(org,sale) DO NOTHING;
 END;
CREATE TRIGGER IF NOT EXISTS kb_portal_pin_profile AFTER INSERT ON kb_draft
 WHEN EXISTS(SELECT 1 FROM kb_portal_country WHERE org=NEW.org AND region<>'unknown')
 BEGIN
  UPDATE kb_active_sale SET revision=revision+1,changed=unixepoch()
   WHERE org=NEW.org AND state IN ('draft','reserved')
   AND NOT EXISTS(SELECT 1 FROM kb_sale_portal_uz z WHERE z.org=NEW.org AND z.sale=kb_active_sale.id);
  INSERT INTO kb_sale_portal_uz(org,sale)
   SELECT s.org,s.id FROM kb_active_sale s JOIN kb_portal_country c ON c.org=s.org
   WHERE s.org=NEW.org AND s.state IN ('draft','reserved') AND c.region='uz'
   ON CONFLICT(org,sale) DO NOTHING;
 END;
CREATE TRIGGER IF NOT EXISTS kb_portal_profile_deleted AFTER DELETE ON kb_draft
 WHEN coalesce(CASE WHEN json_valid(OLD.payload) THEN trim(json_extract(OLD.payload,'$.country')) END,'')<>''
 BEGIN
  UPDATE kb_active_sale SET revision=revision+1,changed=unixepoch()
   WHERE org=OLD.org AND state IN ('draft','reserved')
   AND NOT EXISTS(SELECT 1 FROM kb_sale_portal_uz z WHERE z.org=OLD.org AND z.sale=kb_active_sale.id);
 END;
CREATE TRIGGER IF NOT EXISTS kb_portal_new AFTER INSERT ON kb_sale_portal BEGIN
 UPDATE kb_active_sale SET revision=revision+1,changed=unixepoch() WHERE org=NEW.org AND id=NEW.sale;
END;
CREATE TRIGGER IF NOT EXISTS kb_portal_edit AFTER UPDATE OF version ON kb_sale_portal BEGIN
 UPDATE kb_active_sale SET revision=revision+1,changed=unixepoch() WHERE org=NEW.org AND id=NEW.sale;
END;
CREATE TRIGGER IF NOT EXISTS kb_portal_paid AFTER INSERT ON kb_sale_portal_payment BEGIN
 UPDATE kb_active_sale SET revision=revision+1,changed=unixepoch() WHERE org=NEW.org AND id=NEW.sale;
END;
CREATE TRIGGER IF NOT EXISTS kb_portal_contact AFTER UPDATE OF contact ON kb_active_sale
 WHEN OLD.contact IS NOT NEW.contact BEGIN
 UPDATE kb_sale_portal SET valid=0 WHERE org=NEW.org AND sale=NEW.id;
END;
CREATE TRIGGER IF NOT EXISTS kb_portal_profile_changed AFTER UPDATE OF data ON kb_active_traveler
 WHEN OLD.data IS NOT NEW.data BEGIN
 UPDATE kb_sale_portal SET valid=0 WHERE org=NEW.org AND sale=NEW.sale;
END;
CREATE TRIGGER IF NOT EXISTS kb_portal_profile_new AFTER INSERT ON kb_active_traveler BEGIN
 UPDATE kb_sale_portal SET valid=0 WHERE org=NEW.org AND sale=NEW.sale;
END;
CREATE TRIGGER IF NOT EXISTS kb_portal_profile_removed AFTER DELETE ON kb_active_traveler BEGIN
 UPDATE kb_sale_portal SET valid=0 WHERE org=OLD.org AND sale=OLD.sale;
END;
CREATE TRIGGER IF NOT EXISTS kb_portal_cancel AFTER UPDATE OF state ON kb_active_sale
 WHEN NEW.state='cancelled' BEGIN
 DELETE FROM kb_sale_portal WHERE org=NEW.org AND sale=NEW.id;
END;
CREATE VIEW IF NOT EXISTS kb_sale_portal_basis AS
 SELECT s.org,s.id AS sale,s.actor,s.revision,s.state,s.unit_minor*s.party AS total,
  CASE WHEN z.sale IS NOT NULL OR p.scope='uz' THEN 'uz' ELSE coalesce(c.region,'unknown') END AS region,
  p.scope,p.version,p.valid,p.evidence,p.checked,p.amount,coalesce(f.paid,0) AS paid,
  (SELECT max(seq) FROM kb_fin_event e WHERE e.org=s.org AND e.sale=s.id
     AND e.kind IN ('collect','bankReceipt','refund')) AS last_entry
 FROM kb_active_sale s LEFT JOIN kb_portal_country c ON c.org=s.org
 LEFT JOIN kb_sale_portal_uz z ON z.org=s.org AND z.sale=s.id
 LEFT JOIN kb_sale_portal p ON p.org=s.org AND p.sale=s.id
 LEFT JOIN kb_fin_sale f ON f.org=s.org AND f.id=s.id;
CREATE VIEW IF NOT EXISTS kb_sale_portal_state AS
 SELECT b.*,r.evidence AS payment_evidence,r.checked AS payment_checked,
  CASE WHEN b.region='other' THEN 1
   WHEN b.valid=1 AND b.amount=b.total AND (b.scope='uz' OR (b.region='unknown' AND b.scope='other'))
   THEN 1 ELSE 0 END AS ready,
  CASE WHEN b.paid<=0 OR b.region='other' OR (b.region='unknown' AND b.scope='other')
   OR r.checked IS NOT NULL THEN 1 ELSE 0 END AS reconciled
 FROM kb_sale_portal_basis b LEFT JOIN kb_sale_portal_payment r ON r.org=b.org AND r.sale=b.sale
   AND r.version=b.version AND r.last_entry=b.last_entry AND r.amount=b.paid;
-- Enforce the rule in the same statement that commits the reservation or sends an invitation.
CREATE TRIGGER IF NOT EXISTS kb_portal_reserve BEFORE UPDATE OF state ON kb_active_sale
 WHEN NEW.state='reserved' AND OLD.state='draft' AND NOT EXISTS(
  SELECT 1 FROM kb_sale_portal_state WHERE org=OLD.org AND sale=OLD.id AND ready=1)
 BEGIN SELECT RAISE(IGNORE); END;
CREATE TRIGGER IF NOT EXISTS kb_portal_connect BEFORE INSERT ON kb_connect_invite
 WHEN NOT EXISTS(SELECT 1 FROM kb_sale_portal_state WHERE org=NEW.org AND sale=NEW.sale
   AND state='reserved' AND ready=1 AND reconciled=1)
 BEGIN SELECT RAISE(IGNORE); END;
CREATE TRIGGER IF NOT EXISTS kb_portal_send BEFORE UPDATE OF state ON kb_connect_delivery
 WHEN NEW.state='sending' AND NOT EXISTS(SELECT 1 FROM kb_sale_portal_state
   WHERE org=NEW.org AND sale=NEW.sale AND state='reserved' AND ready=1 AND reconciled=1)
 BEGIN SELECT RAISE(IGNORE); END;
