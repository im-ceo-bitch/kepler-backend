-- Master 08. An isolated test organization must be explicitly enrolled on
-- its test database. The migration does not enroll any company.
CREATE TABLE IF NOT EXISTS kb_collection_sandbox (
 org TEXT PRIMARY KEY, tenant TEXT NOT NULL UNIQUE, enabled INTEGER NOT NULL CHECK(enabled IN(0,1))
);
CREATE TABLE IF NOT EXISTS kb_collection_start (
 link TEXT NOT NULL, session TEXT NOT NULL UNIQUE, at INTEGER NOT NULL
);
CREATE TRIGGER IF NOT EXISTS kb_collection_start_keep BEFORE UPDATE ON kb_collection_start
 BEGIN SELECT RAISE(ABORT,'immutable start'); END;
CREATE TRIGGER IF NOT EXISTS kb_collection_start_retain BEFORE DELETE ON kb_collection_start
 BEGIN SELECT RAISE(ABORT,'immutable start'); END;
CREATE TABLE IF NOT EXISTS kb_collection_dispatch (
 session TEXT PRIMARY KEY, outcome TEXT NOT NULL CHECK(json_valid(outcome))
);
CREATE TRIGGER IF NOT EXISTS kb_collection_dispatch_keep BEFORE UPDATE ON kb_collection_dispatch
 BEGIN SELECT RAISE(ABORT,'immutable dispatch'); END;
CREATE TRIGGER IF NOT EXISTS kb_collection_dispatch_retain BEFORE DELETE ON kb_collection_dispatch
 BEGIN SELECT RAISE(ABORT,'immutable dispatch'); END;

-- Master 08. Only an isolated sandbox organization may be configured by the
-- Worker. The server authenticates Kepler evidence before invoking commit.sql.
-- Preserve every accepted snapshot. A checkout redirect is never a receipt.
CREATE TABLE IF NOT EXISTS kb_collection_log(
 seq INTEGER PRIMARY KEY AUTOINCREMENT,
 org TEXT NOT NULL, sale TEXT NOT NULL, actor TEXT NOT NULL REFERENCES kb_people(uid),
 id TEXT NOT NULL, revision INTEGER NOT NULL CHECK(revision>0),
 command TEXT NOT NULL, fingerprint TEXT NOT NULL, created INTEGER NOT NULL DEFAULT(unixepoch()),
 tenant TEXT NOT NULL, intent TEXT, bind_intent INTEGER NOT NULL CHECK(bind_intent IN(0,1)),
 status TEXT NOT NULL CHECK(status IN ('preparing','open','review','captured','settled',
   'refundPending','refunded','dispute','reversed','failed')),
 amount INTEGER NOT NULL CHECK(amount BETWEEN 1 AND 500000000),
 online INTEGER NOT NULL CHECK(online BETWEEN 0 AND 9007199254740991),
 refunded INTEGER NOT NULL CHECK(refunded BETWEEN 0 AND online),
 delta INTEGER NOT NULL CHECK(delta BETWEEN -amount AND amount),
 statement TEXT COLLATE NOCASE, data TEXT NOT NULL CHECK(json_valid(data)),
 FOREIGN KEY(org,sale) REFERENCES kb_active_sale(org,id),
 UNIQUE(org,sale,revision), UNIQUE(org,command),
 CHECK(online-refunded<=amount AND (delta=0)=(statement IS NULL)),
 CHECK(bind_intent=0 OR intent IS NOT NULL)
);
CREATE UNIQUE INDEX IF NOT EXISTS kb_collection_link ON kb_collection_log(id) WHERE revision=1;
CREATE UNIQUE INDEX IF NOT EXISTS kb_collection_account ON kb_collection_log(tenant,sale COLLATE NOCASE) WHERE revision=1;
CREATE UNIQUE INDEX IF NOT EXISTS kb_collection_intent ON kb_collection_log(tenant,intent COLLATE NOCASE) WHERE bind_intent=1;
CREATE UNIQUE INDEX IF NOT EXISTS kb_collection_statement ON kb_collection_log(tenant,statement) WHERE statement IS NOT NULL;
CREATE INDEX IF NOT EXISTS kb_collection_lookup ON kb_collection_log(id,revision);
CREATE TRIGGER IF NOT EXISTS kb_collection_preserve BEFORE UPDATE ON kb_collection_log
 BEGIN SELECT RAISE(ABORT,'COLLECTION_IMMUTABLE'); END;
CREATE TRIGGER IF NOT EXISTS kb_collection_retain BEFORE DELETE ON kb_collection_log
 BEGIN SELECT RAISE(ABORT,'COLLECTION_IMMUTABLE'); END;
CREATE VIEW IF NOT EXISTS kb_collection_current AS
 SELECT c.* FROM kb_collection_log c WHERE NOT EXISTS(
  SELECT 1 FROM kb_collection_log n WHERE n.org=c.org AND n.sale=c.sale AND n.revision>c.revision
 );
-- The sale contract keeps its historical face value. Only a paid-out
-- voluntary refund with verified Travel reductions decreases the price.
-- Dispute debits affect receipts and debt, never the agreed service price.
CREATE INDEX IF NOT EXISTS kb_collection_reductions ON kb_collection_log(org,sale,delta)
 WHERE status='refunded' AND delta<0;
CREATE VIEW IF NOT EXISTS kb_collection_balance AS
 SELECT org,id,actor,title,group_id,start_day,party,originalMinor-reductionMinor AS total,
    paid,request_id,originalMinor,reductionMinor FROM (
   SELECT f.org,f.id,f.actor,f.title,f.group_id,f.start_day,f.party,f.total AS originalMinor,
    f.paid,f.request_id,coalesce((SELECT sum(-c.delta) FROM kb_collection_log c
     WHERE c.org=f.org AND c.sale=f.id AND c.status='refunded' AND c.delta<0
       AND json_extract(c.data,'$.reducedMinor')>=-c.delta),0) AS reductionMinor
   FROM kb_fin_sale f
 );
-- Cases and statement postings are independent. A closed dispute with
-- a previous debit still needs a matching recovery credit. Reconciliation
-- of one case must not unlock another outstanding case on the same sale.
CREATE VIEW IF NOT EXISTS kb_collection_unresolved AS
 SELECT c.org,c.sale FROM kb_collection_current c WHERE
   c.status NOT IN ('settled','refunded','reversed','failed')
   OR json_extract(c.data,'$.issue') IS NOT NULL
   OR coalesce(json_extract(c.data,'$.creditMinor'),0)>0
   OR EXISTS(
     SELECT 1 FROM json_each(c.data,'$.returns') r WHERE CASE
      WHEN json_extract(r.value,'$.kind')='refund'
        AND json_extract(r.value,'$.status') IN ('failed','canceled') THEN 0
      WHEN json_extract(r.value,'$.kind')='refund' AND json_extract(r.value,'$.status')='succeeded'
        THEN NOT EXISTS(SELECT 1 FROM kb_collection_log x WHERE x.org=c.org AND x.sale=c.sale
           AND x.statement='iu8.refund.'||json_extract(r.value,'$.id') AND -x.delta=json_extract(r.value,'$.amountMinor'))
      WHEN json_extract(r.value,'$.kind')='dispute' AND json_extract(r.value,'$.status')='lost'
        THEN NOT EXISTS(SELECT 1 FROM kb_collection_log x WHERE x.org=c.org AND x.sale=c.sale
           AND x.statement='iu8.dispute.'||json_extract(r.value,'$.id') AND -x.delta=json_extract(r.value,'$.amountMinor'))
      WHEN json_extract(r.value,'$.kind')='dispute' AND json_extract(r.value,'$.status') IN ('won','recovered')
        THEN EXISTS(SELECT 1 FROM kb_collection_log x WHERE x.org=c.org AND x.sale=c.sale
           AND x.statement='iu8.dispute.'||json_extract(r.value,'$.id')
           AND NOT EXISTS(SELECT 1 FROM kb_collection_log y WHERE y.org=c.org AND y.sale=c.sale
              AND y.statement='iu8.recovery.'||json_extract(r.value,'$.id') AND y.delta=-x.delta))
      ELSE 1 END);
-- Read the non-Kepler portion directly from the immutable journal. Ordering
-- once by sequence provides stable receipt identities across device retries.
CREATE VIEW IF NOT EXISTS kb_collection_sale AS
 SELECT s.org,s.id,s.actor,s.group_id,s.group_revision,s.party,s.unit_minor,s.start_day,s.deadline_day,
 s.revision,f.originalMinor AS total,f.reductionMinor,f.paid,f.request_id,
 (SELECT amount FROM kb_fin_event r WHERE r.org=s.org AND r.id=f.request_id) requested,
 EXISTS(SELECT 1 FROM kb_active_pay p WHERE p.org=s.org AND p.sale=s.id) legacy,
 coalesce((SELECT phase FROM kb_departure_stage d WHERE d.org=s.org AND d.departure=s.group_id),'planned') phase,
 'USD' currency,unixepoch() AS now,
 (SELECT json_group_array(json_object('id',id,'kind',kind,'amountMinor',amount,'created',created))
   FROM (SELECT e.id,e.kind,e.amount,e.created FROM kb_fin_event e
     WHERE e.org=s.org AND e.sale=s.id AND e.kind IN ('collect','bankReceipt','refund')
     AND e.witness IS NOT 'iumrah.pay' ORDER BY e.seq)) receipts
 FROM kb_active_sale s JOIN kb_collection_balance f ON f.org=s.org AND f.id=s.id;
-- Cashiers need a still-active grant and a pending request. Only the
-- originating cashier may keep reading the receipt after the request clears.
CREATE VIEW IF NOT EXISTS kb_collection_access AS
 SELECT a.hash,a.device,a.uid,a.role,a.role='owner' AS owner,s.*,
 c.data,s.phase<>'closed' AND s.legacy=0 AND c.id IS NULL
   AND s.paid>=0 AND s.paid<s.total AND (s.request_id IS NULL OR s.requested=s.total-s.paid) AS canCreate,
 s.phase<>'closed' AND s.legacy=0 AND c.id IS NOT NULL
   AND (a.role='owner' OR (a.role IN ('admin','operator') AND a.uid=s.actor)
     OR s.request_id IS NOT NULL) AS canRefresh
 FROM kb_fin_access a JOIN kb_collection_sale s ON s.org=a.org
 LEFT JOIN kb_collection_current c ON c.org=s.org AND c.sale=s.id
 WHERE a.role='owner' OR (a.role IN ('admin','operator') AND a.uid=s.actor)
 OR (a.cashier=1 AND a.mode IN ('cashier','hybrid') AND
    (s.request_id IS NOT NULL OR EXISTS(SELECT 1 FROM kb_collection_log x
       WHERE x.org=s.org AND x.sale=s.id AND x.revision=1 AND x.actor=a.uid)));

-- Legacy checkout and collection reservations are mutually exclusive. The
-- active sale lock covers both manual and split tenders and cash requests.
CREATE TRIGGER IF NOT EXISTS kb_collection_one_checkout BEFORE INSERT ON kb_active_pay
 WHEN EXISTS(SELECT 1 FROM kb_collection_log c WHERE c.org=NEW.org AND c.sale=NEW.sale)
 BEGIN SELECT RAISE(IGNORE); END;
CREATE TRIGGER IF NOT EXISTS kb_collection_cash_guard BEFORE INSERT ON kb_fin_event
 WHEN NEW.sale IS NOT NULL AND NEW.kind IN ('request','cancel','collect','bankReceipt','refund')
 AND NEW.witness IS NOT 'iumrah.pay' AND EXISTS(
    SELECT 1 FROM kb_collection_current c WHERE c.org=NEW.org AND c.sale=NEW.sale AND
    ((NEW.kind IN ('collect','bankReceipt','request') AND NEW.amount>(
       SELECT b.total-b.paid FROM kb_collection_balance b WHERE b.org=NEW.org AND b.id=NEW.sale)) OR
     EXISTS(SELECT 1 FROM kb_collection_unresolved u WHERE u.org=c.org AND u.sale=c.sale) OR
     (NEW.kind='refund' AND NEW.amount>(
      SELECT coalesce(sum(iif(e.kind='refund',-e.amount,e.amount)),0) FROM kb_fin_event e
      WHERE e.org=NEW.org AND e.sale=NEW.sale AND e.kind IN ('collect','bankReceipt','refund')
        AND e.witness IS NOT 'iumrah.pay')))
 ) BEGIN SELECT RAISE(IGNORE); END;
CREATE TRIGGER IF NOT EXISTS kb_collection_close_guard BEFORE INSERT ON kb_close_event
 WHEN NEW.action='close' AND EXISTS(
   SELECT 1 FROM kb_active_sale s JOIN kb_collection_unresolved c ON c.org=s.org AND c.sale=s.id
   WHERE s.org=NEW.org AND s.group_id=NEW.departure)
 BEGIN SELECT RAISE(IGNORE); END;
-- Invalidate stale cash forms when the reservation changes. Postings use
-- kb_fin_post instead. An unchanged refresh does not tick either clock.
CREATE TRIGGER IF NOT EXISTS kb_collection_tick AFTER INSERT ON kb_collection_log
 WHEN NEW.delta=0 AND NOT EXISTS(
  SELECT 1 FROM kb_collection_log c WHERE c.org=NEW.org AND c.sale=NEW.sale AND c.revision=NEW.revision-1
    AND c.status=NEW.status)
 BEGIN
  INSERT INTO kb_fin_clock(org,revision) VALUES(NEW.org,1)
   ON CONFLICT(org) DO UPDATE SET revision=revision+1;
  UPDATE kb_active_sale SET revision=revision+1,changed=unixepoch() WHERE org=NEW.org AND id=NEW.sale;
 END;
-- Journal and denomination are in the same statement as the immutable
-- decision. A confirmed credit retires a matching cashier request atomically.
CREATE TRIGGER IF NOT EXISTS kb_collection_post AFTER INSERT ON kb_collection_log
 WHEN NEW.delta<>0
 BEGIN
  INSERT INTO kb_fin_event(org,id,actor,kind,amount,sale,group_id,ref,note,witness,fingerprint)
   SELECT NEW.org,lower(hex(randomblob(4))||'-'||hex(randomblob(2))||'-4'||substr(hex(randomblob(2)),2)
     ||'-8'||substr(hex(randomblob(2)),2)||'-'||hex(randomblob(6))),
     NEW.actor,'cancel',0,NEW.sale,p.group_id,p.id,'iUmrah Pay · Оплачено онлайн','iumrah.pay',NEW.fingerprint
   FROM kb_fin_pending p WHERE NEW.delta>0 AND p.org=NEW.org AND p.sale=NEW.sale AND p.kind='request';
  INSERT INTO kb_fin_event(org,id,actor,kind,amount,sale,group_id,source,target,note,witness,fingerprint)
   SELECT NEW.org,NEW.command,NEW.actor,iif(NEW.delta>0,'bankReceipt','refund'),abs(NEW.delta),NEW.sale,
     s.group_id,iif(NEW.delta<0,'bank',NULL),iif(NEW.delta>0,'bank',NULL),
     CASE WHEN NEW.delta>0 THEN 'iUmrah Pay · Зачисление' WHEN NEW.status='reversed'
       THEN 'iUmrah Pay · Списание по спору' ELSE 'iUmrah Pay · Возврат' END,'iumrah.pay',NEW.fingerprint
   FROM kb_active_sale s WHERE s.org=NEW.org AND s.id=NEW.sale AND s.state='reserved';
  SELECT CASE WHEN NOT EXISTS(SELECT 1 FROM kb_fin_event e WHERE e.org=NEW.org AND e.id=NEW.command
   AND e.witness='iumrah.pay' AND e.sale=NEW.sale AND e.amount=abs(NEW.delta))
   THEN RAISE(ABORT,'COLLECTION_LEDGER_CONFLICT') END;
  INSERT INTO kb_cash_book(org,id,currency,native_minor,bank_ref)
   VALUES(NEW.org,NEW.command,'USD',abs(NEW.delta),NEW.statement);
 END;
