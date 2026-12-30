-- Block 04. Append-only organization journal, USD cents. No sandbox payment data.
CREATE TABLE IF NOT EXISTS kb_fin_event(
 seq INTEGER PRIMARY KEY AUTOINCREMENT, org TEXT NOT NULL REFERENCES kb_org(id),
 id TEXT NOT NULL, actor TEXT NOT NULL REFERENCES kb_people(uid),
 kind TEXT NOT NULL CHECK(kind IN ('policy','grant','revoke','request','cancel','collect','bankReceipt','handover','accept','deposit','expense','refund','count','invoice','settle','opening','recoverCash')),
 amount INTEGER NOT NULL CHECK(typeof(amount)='integer' AND amount BETWEEN 0 AND (CASE WHEN kind='count' THEN 9007199254740991 ELSE 500000000 END)),
 sale TEXT, group_id TEXT, source TEXT, target TEXT, ref TEXT, expected INTEGER,
 note TEXT NOT NULL CHECK(length(note)<=160), created INTEGER NOT NULL DEFAULT (unixepoch()),
 witness TEXT, fingerprint TEXT NOT NULL,
 UNIQUE(org,id), FOREIGN KEY(org,sale) REFERENCES kb_active_sale(org,id),
 FOREIGN KEY(org,ref) REFERENCES kb_fin_event(org,id),
 CHECK(source IS NULL OR target IS NULL OR source<>target),
 CHECK((kind IN ('policy','grant','revoke','cancel') AND amount=0) OR kind='count'
    OR (kind NOT IN ('policy','grant','revoke','cancel','count') AND amount>0))
);
CREATE INDEX IF NOT EXISTS kb_fin_ledger ON kb_fin_event(org,seq);
CREATE INDEX IF NOT EXISTS kb_fin_receipts ON kb_fin_event(org,sale,kind);
CREATE INDEX IF NOT EXISTS kb_fin_type ON kb_fin_event(org,kind,seq);
CREATE INDEX IF NOT EXISTS kb_fin_target ON kb_fin_event(org,target,seq);
CREATE INDEX IF NOT EXISTS kb_fin_source ON kb_fin_event(org,source,seq);
CREATE INDEX IF NOT EXISTS kb_fin_shift ON kb_fin_event(org,actor,seq) WHERE kind='count';
CREATE INDEX IF NOT EXISTS kb_fin_ref ON kb_fin_event(org,ref,kind);
CREATE INDEX IF NOT EXISTS kb_fin_group ON kb_fin_event(org,group_id,seq);
CREATE UNIQUE INDEX IF NOT EXISTS kb_fin_once ON kb_fin_event(org,ref)
 WHERE ref IS NOT NULL AND kind IN ('cancel','collect','accept');
CREATE UNIQUE INDEX IF NOT EXISTS kb_fin_opening ON kb_fin_event(org,target) WHERE kind='opening';
CREATE TRIGGER IF NOT EXISTS kb_fin_immutable_update BEFORE UPDATE ON kb_fin_event
 BEGIN SELECT RAISE(ABORT,'IMMUTABLE_FINANCE_EVENT'); END;
CREATE TRIGGER IF NOT EXISTS kb_fin_immutable_delete BEFORE DELETE ON kb_fin_event
 BEGIN SELECT RAISE(ABORT,'IMMUTABLE_FINANCE_EVENT'); END;
CREATE TABLE IF NOT EXISTS kb_fin_clock(
 org TEXT PRIMARY KEY REFERENCES kb_org(id), revision INTEGER NOT NULL CHECK(revision>0)
);
CREATE TRIGGER IF NOT EXISTS kb_fin_post AFTER INSERT ON kb_fin_event
 BEGIN
  INSERT INTO kb_fin_clock(org,revision) VALUES(NEW.org,1)
   ON CONFLICT(org) DO UPDATE SET revision=revision+1;
  UPDATE kb_active_sale SET revision=revision+1,changed=unixepoch()
   WHERE org=NEW.org AND id=NEW.sale AND state='reserved';
 END;
CREATE TRIGGER IF NOT EXISTS kb_fin_reserve AFTER UPDATE OF state ON kb_active_sale
 WHEN NEW.state<>OLD.state AND (NEW.state='reserved' OR OLD.state='reserved')
 BEGIN
  INSERT INTO kb_fin_clock(org,revision) VALUES(NEW.org,1)
   ON CONFLICT(org) DO UPDATE SET revision=revision+1;
 END;
CREATE TRIGGER IF NOT EXISTS kb_fin_member AFTER UPDATE OF role,member,revoked,version ON kb_invitation
 WHEN OLD.member IS NOT NULL OR NEW.member IS NOT NULL
 BEGIN
  INSERT INTO kb_fin_clock(org,revision) VALUES(NEW.org,1)
   ON CONFLICT(org) DO UPDATE SET revision=revision+1;
 END;
CREATE TRIGGER IF NOT EXISTS kb_fin_new_member AFTER INSERT ON kb_invitation WHEN NEW.member IS NOT NULL
 BEGIN
  INSERT INTO kb_fin_clock(org,revision) VALUES(NEW.org,1)
   ON CONFLICT(org) DO UPDATE SET revision=revision+1;
 END;
CREATE TRIGGER IF NOT EXISTS kb_fin_owner AFTER UPDATE OF owner ON kb_org WHEN NEW.owner<>OLD.owner
 BEGIN
  INSERT INTO kb_fin_clock(org,revision) VALUES(NEW.id,1)
   ON CONFLICT(org) DO UPDATE SET revision=revision+1;
 END;

-- The grant follows an accepted membership version. Re-invitation cannot revive an old grant.
CREATE VIEW IF NOT EXISTS kb_fin_member_access AS
 SELECT o.id org,o.owner uid,
  CASE WHEN coalesce(json_extract(b.payload,'$.ownerPending'),0)=1 THEN 'operator' ELSE 'owner' END role,
  0 cashier,NULL witness
 FROM kb_org o LEFT JOIN kb_draft b ON b.org=o.id WHERE o.legal<>'suspended'
 UNION ALL
 SELECT i.org,i.member,i.role,coalesce((
  SELECT e.kind='grant' AND e.witness=i.id||':'||i.version FROM kb_fin_event e
  WHERE e.org=i.org AND e.target=i.member AND e.kind IN ('grant','revoke')
  ORDER BY e.seq DESC LIMIT 1),0),i.id||':'||i.version
 FROM kb_invitation i JOIN kb_org o ON o.id=i.org
 WHERE i.member IS NOT NULL AND i.revoked IS NULL AND o.legal<>'suspended';

CREATE VIEW IF NOT EXISTS kb_fin_access AS
 SELECT a.hash,a.device,a.uid,a.org,m.role,m.cashier,coalesce(v.revision,0) revision,
  coalesce((SELECT target FROM kb_fin_event e WHERE e.org=a.org AND e.kind='policy' ORDER BY seq DESC LIMIT 1),'owner') mode
 FROM kb_native_access a JOIN kb_fin_member_access m ON a.uid=m.uid AND a.org=m.org
 LEFT JOIN kb_fin_clock v ON v.org=a.org
 WHERE m.role IN ('owner','admin','operator') OR m.cashier=1;

CREATE VIEW IF NOT EXISTS kb_fin_pending AS
 SELECT e.*,e.amount-coalesce((SELECT sum(x.amount) FROM kb_fin_event x
   WHERE x.org=e.org AND x.ref=e.id AND x.kind='settle'),0) remaining
 FROM kb_fin_event e
 WHERE e.kind IN ('request','handover','invoice')
 AND NOT EXISTS(SELECT 1 FROM kb_fin_event x WHERE x.org=e.org AND x.ref=e.id AND x.kind IN ('collect','cancel','accept'))
 AND (e.kind<>'invoice' OR e.amount>coalesce((SELECT sum(x.amount) FROM kb_fin_event x
   WHERE x.org=e.org AND x.ref=e.id AND x.kind='settle'),0));

-- Custody is derived only from posted receipts, refunds, expenses and completed transfers.
CREATE VIEW IF NOT EXISTS kb_fin_movement AS
 SELECT org,target account,amount delta,seq FROM kb_fin_event
  WHERE kind IN ('collect','bankReceipt','accept','deposit','opening','recoverCash')
 UNION ALL
 SELECT org,source,-amount,seq FROM kb_fin_event
  WHERE kind IN ('refund','expense','settle','accept','deposit','recoverCash');

CREATE VIEW IF NOT EXISTS kb_fin_sale AS
 SELECT s.org,s.id,s.actor,s.title,s.group_id,s.start_day,s.party,s.unit_minor*s.party total,
 coalesce((SELECT sum(CASE e.kind WHEN 'refund' THEN -e.amount ELSE e.amount END)
  FROM kb_fin_event e WHERE e.org=s.org AND e.sale=s.id AND e.kind IN ('collect','bankReceipt','refund')),0) paid,
 (SELECT p.id FROM kb_fin_pending p WHERE p.org=s.org AND p.sale=s.id AND p.kind='request') request_id
 FROM kb_active_sale s WHERE s.state='reserved';
