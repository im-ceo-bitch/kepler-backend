-- Master 05. Preserve the original append-only USD journal and its revision.
-- Amounts are integer hundredths. Each rate is native units per USD, in millionths.
CREATE TABLE IF NOT EXISTS kb_cash_book(
 org TEXT NOT NULL, id TEXT NOT NULL, currency TEXT NOT NULL CHECK(currency IN ('USD','SAR','EUR','UZS')),
 native_minor INTEGER NOT NULL CHECK(native_minor BETWEEN 1 AND 9007199254740991),
 rate_micros INTEGER CHECK(rate_micros BETWEEN 1 AND 1000000000000),
 bank_ref TEXT COLLATE NOCASE CHECK(length(bank_ref) BETWEEN 3 AND 80),
 split_id TEXT, peer TEXT,
 PRIMARY KEY(org,id), FOREIGN KEY(org,id) REFERENCES kb_fin_event(org,id),
 FOREIGN KEY(org,peer) REFERENCES kb_fin_event(org,id),
 FOREIGN KEY(org,split_id) REFERENCES kb_fin_event(org,id),
 CHECK((peer IS NULL)=(split_id IS NULL) AND (peer IS NULL OR peer<>id))
);
CREATE UNIQUE INDEX IF NOT EXISTS kb_cash_bank_once ON kb_cash_book(org,bank_ref) WHERE bank_ref IS NOT NULL;
CREATE TRIGGER IF NOT EXISTS kb_cash_book_lock BEFORE UPDATE ON kb_cash_book
 BEGIN SELECT RAISE(ABORT,'IMMUTABLE_CASH_BOOK'); END;
CREATE TRIGGER IF NOT EXISTS kb_cash_book_keep BEFORE DELETE ON kb_cash_book
 BEGIN SELECT RAISE(ABORT,'IMMUTABLE_CASH_BOOK'); END;

-- Custody transfers carry the actual denomination with them. Acceptance never
-- takes a replacement amount or rate from the recipient.
CREATE VIEW IF NOT EXISTS kb_cash_units AS
 SELECT m.org,m.account,m.seq,m.delta,coalesce(b.currency,'USD') currency,
  iif(m.delta>0,1,-1)*coalesce(b.native_minor,e.amount) units
 FROM kb_fin_movement m JOIN kb_fin_event e ON m.org=e.org AND m.seq=e.seq
 LEFT JOIN kb_cash_book b ON b.org=e.org AND b.id=iif(e.kind='accept',e.ref,e.id);
CREATE VIEW IF NOT EXISTS kb_cash_pocket AS
 SELECT org,account,currency,sum(units) units,sum(delta) book,sum(held) held,sum(held_book) held_book
 FROM (
   SELECT org,account,currency,units,delta,0 held,0 held_book FROM kb_cash_units
   UNION ALL
   SELECT p.org,p.source,coalesce(b.currency,'USD'),0,0,coalesce(b.native_minor,p.amount),p.amount
   FROM kb_fin_pending p LEFT JOIN kb_cash_book b ON b.org=p.org AND b.id=p.id WHERE p.kind='handover'
 ) GROUP BY org,account,currency;

-- A bank reconciliation is independent of the employee's shift boundary.
-- Capturing a discrepancy never posts an invented adjustment.
CREATE TABLE IF NOT EXISTS kb_cash_audit(
 ordinal INTEGER PRIMARY KEY AUTOINCREMENT, org TEXT NOT NULL REFERENCES kb_org(id),
 id TEXT NOT NULL, actor TEXT NOT NULL REFERENCES kb_people(uid), account TEXT NOT NULL,
 at_seq INTEGER NOT NULL, changed INTEGER NOT NULL DEFAULT(unixepoch()),
 expected INTEGER NOT NULL, actual INTEGER NOT NULL, note TEXT NOT NULL, fingerprint TEXT NOT NULL,
 counts TEXT NOT NULL CHECK(json_valid(counts)), differences TEXT NOT NULL CHECK(json_valid(differences)),
 UNIQUE(org,id), CHECK(account=actor OR account='bank')
);
CREATE INDEX IF NOT EXISTS kb_cash_audit_recent ON kb_cash_audit(org,account,ordinal);
CREATE TRIGGER IF NOT EXISTS kb_cash_audit_lock BEFORE UPDATE ON kb_cash_audit
 BEGIN SELECT RAISE(ABORT,'IMMUTABLE_CASH_AUDIT'); END;
CREATE TRIGGER IF NOT EXISTS kb_cash_audit_keep BEFORE DELETE ON kb_cash_audit
 BEGIN SELECT RAISE(ABORT,'IMMUTABLE_CASH_AUDIT'); END;
CREATE TRIGGER IF NOT EXISTS kb_cash_bank_clock AFTER INSERT ON kb_cash_audit WHEN NEW.account='bank'
 BEGIN
  INSERT INTO kb_fin_clock(org,revision) VALUES(NEW.org,1)
   ON CONFLICT(org) DO UPDATE SET revision=revision+1;
 END;
CREATE VIEW IF NOT EXISTS kb_cash_latest AS
 SELECT a.*,json_array_length(a.differences)=0 balanced,
  EXISTS(SELECT 1 FROM kb_fin_movement m WHERE m.org=a.org AND m.account=a.account AND m.seq>a.at_seq) dirty
 FROM kb_cash_audit a WHERE NOT EXISTS(
  SELECT 1 FROM kb_cash_audit n WHERE n.org=a.org AND n.account=a.account AND n.ordinal>a.ordinal);

-- Trace shared custody forward only. A transfer after a trip receipt needs
-- confirmation on both sides, even when it has no sale or group of its own.
CREATE VIEW IF NOT EXISTS kb_cash_trip_account AS
 WITH RECURSIVE flow(org,departure,account,seq) AS (
  SELECT e.org,e.group_id,m.account,e.seq FROM kb_fin_event e JOIN kb_fin_movement m
   ON m.org=e.org AND m.seq=e.seq WHERE e.group_id IS NOT NULL
  UNION
  SELECT f.org,f.departure,t.target,t.seq FROM flow f JOIN kb_fin_event t
   ON t.org=f.org AND t.source=f.account AND t.seq>f.seq AND t.kind IN ('accept','deposit','recoverCash')
 )
 SELECT org,departure,account,max(seq) seq FROM flow GROUP BY org,departure,account;
CREATE VIEW IF NOT EXISTS kb_cash_open_checks AS
 SELECT f.org,f.departure,f.account FROM kb_cash_trip_account f
 LEFT JOIN kb_cash_latest a ON a.org=f.org AND a.account=f.account
 WHERE EXISTS(SELECT 1 FROM kb_fin_pending h WHERE h.org=f.org AND h.source=f.account AND h.kind='handover')
 OR ((a.ordinal IS NULL OR a.balanced=0 OR a.at_seq<f.seq OR EXISTS(
      SELECT 1 FROM kb_fin_event t WHERE t.org=f.org AND t.source=f.account AND t.seq>a.at_seq
       AND t.kind IN ('accept','deposit','recoverCash')))
    AND NOT (EXISTS(SELECT 1 FROM kb_fin_event r WHERE r.org=f.org AND r.kind='recoverCash'
           AND r.source=f.account AND r.seq>=f.seq)
     AND NOT EXISTS(SELECT 1 FROM kb_cash_pocket b WHERE b.org=f.org AND b.account=f.account AND b.units<>0)
     AND NOT EXISTS(SELECT 1 FROM kb_fin_member_access k WHERE k.org=f.org AND k.uid=f.account
       AND (k.role IN ('owner','admin','operator') OR k.cashier=1))));

-- Master 05. An immutable command is the new revision and the audit record.
-- No mode is opted in by migration. Financial closure never marks a trip returned.
CREATE TABLE IF NOT EXISTS kb_close_event(
 org TEXT NOT NULL, departure TEXT NOT NULL, revision INTEGER NOT NULL CHECK(revision>0),
 id TEXT NOT NULL, actor TEXT NOT NULL REFERENCES kb_people(uid),
 action TEXT NOT NULL CHECK(action IN ('gather','depart','return','close','reopen','dispute','refundDue','resolve')),
 phase TEXT NOT NULL CHECK(phase IN ('planned','gathering','departed','returned','closed')),
 note TEXT NOT NULL CHECK(length(trim(note)) BETWEEN 3 AND 160),
 amount INTEGER, reference TEXT, fingerprint TEXT NOT NULL,
 paid INTEGER, expense INTEGER, profit INTEGER,
 created INTEGER NOT NULL DEFAULT (unixepoch()),
 PRIMARY KEY(org,departure,revision), UNIQUE(org,id),
 FOREIGN KEY(org,departure) REFERENCES kb_departure_ops(org,departure),
 CHECK((action IN ('dispute','refundDue') AND amount IS NOT NULL AND amount BETWEEN 1 AND 500000000)
   OR (action NOT IN ('dispute','refundDue') AND amount IS NULL)),
 CHECK((action='close' AND paid IS NOT NULL AND expense IS NOT NULL AND profit IS NOT NULL AND profit=paid-expense)
   OR (action<>'close' AND paid IS NULL AND expense IS NULL AND profit IS NULL)),
 CHECK(action<>'resolve' OR reference IS NOT NULL)
);
CREATE UNIQUE INDEX IF NOT EXISTS kb_close_resolution ON kb_close_event(org,departure,reference)
 WHERE action='resolve';
CREATE INDEX IF NOT EXISTS kb_close_action ON kb_close_event(org,departure,action,revision);
CREATE TRIGGER IF NOT EXISTS kb_close_no_edit BEFORE UPDATE ON kb_close_event
 BEGIN SELECT RAISE(ABORT,'IMMUTABLE_DEPARTURE_EVENT'); END;
CREATE TRIGGER IF NOT EXISTS kb_close_no_delete BEFORE DELETE ON kb_close_event
 BEGIN SELECT RAISE(ABORT,'IMMUTABLE_DEPARTURE_EVENT'); END;
CREATE VIEW IF NOT EXISTS kb_close_issue AS
 SELECT e.* FROM kb_close_event e WHERE e.action IN ('dispute','refundDue')
 AND NOT EXISTS(SELECT 1 FROM kb_close_event x WHERE x.org=e.org AND x.departure=e.departure
    AND x.action='resolve' AND x.reference=e.id);
CREATE VIEW IF NOT EXISTS kb_departure_stage AS
 SELECT b.org,b.departure,coalesce(e.revision,0) AS revision,coalesce(e.phase,'planned') AS phase
 FROM kb_departure_ops b LEFT JOIN kb_close_event e ON e.org=b.org AND e.departure=b.departure
 AND e.revision=(SELECT max(x.revision) FROM kb_close_event x WHERE x.org=b.org AND x.departure=b.departure);

-- Old clients cannot detach a live book by editing its dated copy or changing procurement mode.
CREATE TRIGGER IF NOT EXISTS kb_close_freeze_plan BEFORE UPDATE ON kb_planning
 WHEN OLD.kind='departure' AND EXISTS(SELECT 1 FROM kb_departure_stage s
   WHERE s.org=OLD.org AND s.departure=OLD.id AND s.revision>0 AND
    (s.phase<>'planned' OR EXISTS(SELECT 1 FROM kb_close_issue x WHERE x.org=s.org AND x.departure=s.departure)))
 BEGIN SELECT RAISE(IGNORE); END;
CREATE TRIGGER IF NOT EXISTS kb_close_freeze_book BEFORE UPDATE ON kb_departure_ops
 WHEN EXISTS(SELECT 1 FROM kb_departure_stage s WHERE s.org=OLD.org AND s.departure=OLD.departure
 AND s.revision>0 AND (
  s.phase='closed'
  OR (json_extract(NEW.payload,'$.mode') IS NOT 'manual' AND
     (s.phase<>'planned' OR EXISTS(SELECT 1 FROM kb_close_issue x WHERE x.org=s.org AND x.departure=s.departure)))
  OR (s.phase IN ('departed','returned') AND (
    json_remove(NEW.payload,'$.tasks')<>json_remove(OLD.payload,'$.tasks')
    OR json_array_length(NEW.payload,'$.tasks')<>json_array_length(OLD.payload,'$.tasks')
    OR EXISTS(SELECT 1 FROM json_each(OLD.payload,'$.tasks') t
     LEFT JOIN json_each(NEW.payload,'$.tasks') n ON json_extract(n.value,'$.id')=json_extract(t.value,'$.id')
     WHERE json_extract(t.value,'$.component','$.title','$.route','$.groupID','$.dueDay','$.serviceDay',
              '$.contractID','$.contractRevision','$.partnerRevision') IS NOT
           json_extract(n.value,'$.component','$.title','$.route','$.groupID','$.dueDay','$.serviceDay',
              '$.contractID','$.contractRevision','$.partnerRevision')
       OR (json_extract(t.value,'$.component') IS NOT 'cash' AND json_extract(n.value,'$.status') IS NOT 'done'))
  ))
 ))
 BEGIN SELECT RAISE(IGNORE); END;
-- Keep the accounting clock and evidence for reserved sales intact. Draft
-- cancellation, scan erasure and writes that only update a revision still work.
CREATE TRIGGER IF NOT EXISTS kb_close_no_new_sale BEFORE INSERT ON kb_active_sale
 WHEN EXISTS(SELECT 1 FROM kb_departure_stage s WHERE s.org=NEW.org AND s.departure=NEW.group_id
   AND s.phase IN ('departed','returned','closed'))
 BEGIN SELECT RAISE(IGNORE); END;
CREATE TRIGGER IF NOT EXISTS kb_close_no_rebook BEFORE UPDATE OF state,group_id,party,unit_minor,contact ON kb_active_sale
 WHEN (OLD.state='reserved' OR NEW.state='reserved')
 AND EXISTS(SELECT 1 FROM kb_departure_stage s WHERE s.org=NEW.org AND s.departure IN (NEW.group_id,OLD.group_id)
   AND s.phase IN ('departed','returned','closed'))
 BEGIN SELECT RAISE(IGNORE); END;
CREATE TRIGGER IF NOT EXISTS kb_close_no_profile_edit BEFORE UPDATE OF data ON kb_active_traveler
 WHEN NEW.data IS NOT OLD.data AND EXISTS(SELECT 1 FROM kb_active_sale a JOIN kb_departure_stage s
   ON s.org=a.org AND s.departure=a.group_id WHERE a.org=OLD.org AND a.id=OLD.sale
   AND a.state='reserved' AND s.phase IN ('departed','returned','closed'))
 BEGIN SELECT RAISE(IGNORE); END;
CREATE TRIGGER IF NOT EXISTS kb_close_no_reassignment BEFORE UPDATE ON kb_journey_person
 WHEN EXISTS(SELECT 1 FROM kb_departure_stage s WHERE s.org=OLD.org AND s.departure=OLD.departure
  AND (s.phase IN ('returned','closed') OR (s.phase='departed' AND NEW.group_id IS NOT OLD.group_id)))
 BEGIN SELECT RAISE(IGNORE); END;
CREATE TRIGGER IF NOT EXISTS kb_close_no_schedule_edit BEFORE INSERT ON kb_journey_group
 WHEN EXISTS(SELECT 1 FROM kb_departure_stage s WHERE s.org=NEW.org AND s.departure=NEW.departure
  AND s.phase IN ('returned','closed'))
 BEGIN SELECT RAISE(IGNORE); END;
CREATE TRIGGER IF NOT EXISTS kb_close_no_new_issue BEFORE INSERT ON kb_journey_document
 WHEN EXISTS(SELECT 1 FROM kb_departure_stage s WHERE s.org=NEW.org AND s.departure=NEW.departure
  AND s.phase IN ('returned','closed'))
 BEGIN SELECT RAISE(IGNORE); END;
-- Retire the contact sharing consent when the group returns. Do not store
-- passenger data in the close record. Revoking a PDF remains possible.
CREATE TRIGGER IF NOT EXISTS kb_close_retire_sharing BEFORE INSERT ON kb_close_event
 WHEN NEW.action='return'
 BEGIN
  UPDATE kb_journey_person SET share=0,changed=unixepoch()
   WHERE org=NEW.org AND departure=NEW.departure AND share=1;
  UPDATE kb_journey_group SET guide_binding=NULL,changed=unixepoch()
   WHERE org=NEW.org AND departure=NEW.departure AND guide_binding IS NOT NULL;
 END;
CREATE TRIGGER IF NOT EXISTS kb_close_ledger BEFORE INSERT ON kb_fin_event
 WHEN NEW.group_id IS NOT NULL AND EXISTS(SELECT 1 FROM kb_departure_stage s
  WHERE s.org=NEW.org AND s.departure=NEW.group_id AND s.phase='closed')
 BEGIN SELECT RAISE(IGNORE); END;

-- The cash and journey screens already observe these revisions. Invalidate on
-- actual stage changes, without polling a second endpoint or encoding dates
-- as state. A financial dispute alone must not disturb an active guide.
CREATE TRIGGER IF NOT EXISTS kb_close_phase_clock AFTER INSERT ON kb_close_event
 WHEN NEW.action IN ('gather','depart','return','close','reopen')
 BEGIN
  INSERT INTO kb_fin_clock(org,revision) VALUES(NEW.org,1)
   ON CONFLICT(org) DO UPDATE SET revision=revision+1;
  INSERT INTO kb_journey_clock(org,departure,revision) VALUES(NEW.org,NEW.departure,1)
   ON CONFLICT(org,departure) DO UPDATE SET revision=revision+1;
 END;
