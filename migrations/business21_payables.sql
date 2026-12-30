-- Master 09. Outgoing supplier obligations are isolated from family receivables.
-- Enrollment is deliberately empty. Use only on separate sandbox D1 databases.
CREATE TABLE IF NOT EXISTS kb_payout_sandbox(
 org TEXT PRIMARY KEY,tenant TEXT NOT NULL UNIQUE,enabled INTEGER NOT NULL CHECK(enabled IN(0,1))
);
-- Global company revision serializes invoices, reservations and assignments,
-- including concurrent allocations of a single prepayment to different trips.
CREATE TABLE IF NOT EXISTS kb_pay_event(
 seq INTEGER PRIMARY KEY AUTOINCREMENT,
 org TEXT NOT NULL REFERENCES kb_org(id),actor TEXT NOT NULL REFERENCES kb_people(uid),
 id TEXT NOT NULL CHECK(length(id)=36),revision INTEGER NOT NULL CHECK(revision>0),
 fingerprint TEXT NOT NULL CHECK(length(fingerprint)=64),entity TEXT NOT NULL CHECK(length(entity)=36),
 kind TEXT NOT NULL CHECK(kind IN ('invoice','defer','hold','reserve','pay','allocate','requestRefund','refund')),
 account TEXT, amount INTEGER NOT NULL,fee INTEGER NOT NULL,bank_ref TEXT COLLATE NOCASE,
 data TEXT NOT NULL CHECK(json_valid(data) AND length(CAST(data AS BLOB))<=131072),
 created INTEGER NOT NULL DEFAULT(unixepoch()),UNIQUE(org,revision), UNIQUE(org,id),
 CHECK(json_extract(data,'$.id') IS entity),
 CHECK(json_extract(data,'$.channel') IN ('manual','kepler')),
 CHECK(amount>=0 AND fee>=0 AND amount+fee<=500000000),
 CHECK((kind IN ('pay','hold','refund'))=(amount>0)),
 CHECK((kind IN ('hold','pay','refund'))=(account IS NOT NULL)),
 CHECK(account IS NULL OR account='bank' OR account=actor),
 CHECK(fee=0 OR (kind IN ('pay','hold') AND account='bank')),
 CHECK((kind IN ('pay','refund') AND account IS 'bank')=(bank_ref IS NOT NULL)),
 CHECK(bank_ref IS NULL OR length(bank_ref) BETWEEN 3 AND 80)
);
CREATE INDEX IF NOT EXISTS kb_pay_by_entity ON kb_pay_event(org,entity,revision);
CREATE UNIQUE INDEX IF NOT EXISTS kb_pay_paid_once ON kb_pay_event(org,entity) WHERE kind='pay';
CREATE UNIQUE INDEX IF NOT EXISTS kb_pay_bank_line ON kb_pay_event(org,bank_ref) WHERE bank_ref IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS kb_pay_document ON kb_pay_event(
 org,json_extract(data,'$.supplier'),lower(json_extract(data,'$.number'))) WHERE kind='invoice';
CREATE UNIQUE INDEX IF NOT EXISTS kb_pay_manual_proof ON kb_pay_event(
 org,lower(json_extract(data,'$._manualRef'))) WHERE json_extract(data,'$._manualRef') IS NOT NULL;
CREATE TRIGGER IF NOT EXISTS kb_pay_no_edit BEFORE UPDATE ON kb_pay_event
 BEGIN SELECT RAISE(ABORT,'IMMUTABLE_SUPPLIER_ENTRY'); END;
CREATE TRIGGER IF NOT EXISTS kb_pay_no_delete BEFORE DELETE ON kb_pay_event
 BEGIN SELECT RAISE(ABORT,'IMMUTABLE_SUPPLIER_ENTRY'); END;
CREATE VIEW IF NOT EXISTS kb_pay_latest AS
 SELECT e.org,e.entity,e.data,e.kind,e.revision FROM kb_pay_event e WHERE NOT EXISTS(
 SELECT 1 FROM kb_pay_event n WHERE n.org=e.org AND n.entity=e.entity AND n.revision>e.revision);
-- Invoice lines are fixed at issue. Deferral changes terms, never prices or beneficiaries.
CREATE VIEW IF NOT EXISTS kb_pay_billed AS
 SELECT e.org,e.entity AS invoice,j.value AS order_id,
  json_extract(e.data,'$.channel') channel,json_extract(e.data,'$.supplier') supplier
 FROM kb_pay_event e,json_each(e.data,'$.orderIDs') j WHERE e.kind='invoice';
CREATE VIEW IF NOT EXISTS kb_pay_held AS
 SELECT org,'bank' account,sum(json_extract(data,'$.amountMinor')+json_extract(data,'$.feeMinor')) held
 FROM kb_pay_latest WHERE kind IN ('hold','reserve') GROUP BY org;
-- An advance has one expense. Its allocations attribute that expense to departures,
-- including cents of commission apportioned by the cumulative floor method.
CREATE VIEW IF NOT EXISTS kb_pay_item AS
 SELECT p.org,p.entity,j.key AS line,json_extract(j.value,'$.orderID') order_id,
  json_extract(j.value,'$.amountMinor') principal,json_extract(j.value,'$.refundedMinor') refunded,
  json_extract(j.value,'$._fee') fees,json_extract(p.data,'$.status')='paid' posted,
  EXISTS(SELECT 1 FROM json_each(p.data,'$.refunds') r
    WHERE json_extract(r.value,'$.orderID')=json_extract(j.value,'$.orderID')
     AND json_extract(r.value,'$.status')='pending') pending
 FROM kb_pay_latest p,json_each(p.data,'$.allocations') j WHERE p.kind NOT IN ('invoice','defer');
CREATE VIEW IF NOT EXISTS kb_pay_check AS
 SELECT DISTINCT e.org,s.departure,e.id FROM kb_pay_event e JOIN kb_pay_item i
 ON i.org=e.org AND i.entity=e.entity JOIN kb_supply_order s ON s.agency=i.org AND s.id=i.order_id
 WHERE e.kind='pay' OR (e.kind='refund' AND json_extract(e.data,'$._refundOrder')=i.order_id);
CREATE VIEW IF NOT EXISTS kb_pay_departure AS
 WITH paid AS (
  SELECT org,order_id,sum(principal*posted) paid,sum(fees*posted) fee,sum(refunded) refunded,
   max(pending OR NOT posted) unresolved
  FROM kb_pay_item GROUP BY org,order_id
 ), ledger AS (
  SELECT s.agency org,s.departure,coalesce(p.paid,0) cost,coalesce(p.fee,0) fees,
    coalesce(p.refunded,0) refunds,coalesce(p.unresolved,0) pending,
    CASE WHEN s.status='cancelled' THEN 0 ELSE json_extract(s.data,'$.quote.totalMinor')-coalesce(p.paid,0) END debt,
    s.status='cancelled' AS cancelled,json_extract(s.data,'$.quote.currency') currency
  FROM kb_supply_order s LEFT JOIN paid p ON p.org=s.agency AND p.order_id=s.id
  WHERE s.status IN ('recorded','confirmed','cancelPending') OR (s.status='cancelled' AND p.order_id IS NOT NULL)
 )
 SELECT org,departure,sum(cost) cost,sum(fees) fees,sum(refunds) refunds,
   sum(debt<>0 OR pending OR (cancelled AND cost<>refunds)) openCount,
   sum(CASE WHEN currency='USD' THEN debt ELSE 0 END) outstanding
 FROM ledger GROUP BY org,departure;
-- Prevent a cancellation, a new route or re-pricing under an in-flight transfer.
CREATE TRIGGER IF NOT EXISTS kb_pay_pending_cancellation BEFORE INSERT ON kb_supply_log
 WHEN NEW.action IN ('cancel','approveCancel') AND EXISTS(
   SELECT 1 FROM kb_pay_item i WHERE i.org=NEW.agency AND i.order_id=NEW.id AND (i.pending OR NOT i.posted))
 BEGIN SELECT RAISE(IGNORE); END;
CREATE TRIGGER IF NOT EXISTS kb_pay_freeze_mode BEFORE UPDATE OF payload ON kb_departure_ops
 WHEN json_extract(OLD.payload,'$.mode') IS NOT json_extract(NEW.payload,'$.mode') AND EXISTS(
   SELECT 1 FROM kb_supply_order s JOIN kb_pay_billed b ON s.agency=b.org AND s.id=b.order_id
   WHERE s.agency=OLD.org AND s.departure=OLD.departure AND s.status<>'cancelled')
 BEGIN SELECT RAISE(IGNORE); END;

-- Master 09. A pending transfer reserves USD principal and fees. The
-- underlying custody balance is unchanged until a confirmed single posting.
CREATE VIEW IF NOT EXISTS kb_pay_pocket AS
 SELECT p.org,p.account,p.currency,p.units,p.book,
    p.held+coalesce(h.held,0) AS held,p.held_book+coalesce(h.held,0) AS held_book
 FROM kb_cash_pocket p LEFT JOIN kb_pay_held h
   ON h.org=p.org AND h.account=p.account AND p.currency='USD';

-- Book the actual cash movement exactly once. Assigning all or part of a
-- previously paid advance to orders is a cost allocation, not a second debit.
-- No sale or departure is placed on this shared posting. A supplier credit
-- reverses expense independently of the family's payment and itinerary.
CREATE TRIGGER IF NOT EXISTS kb_pay_money AFTER INSERT ON kb_pay_event
 WHEN NEW.kind IN ('pay','refund')
 BEGIN
  SELECT CASE WHEN NEW.account IS NULL OR NEW.account NOT IN ('bank',NEW.actor)
    OR typeof(NEW.amount)<>'integer' OR NEW.amount<=0 OR typeof(NEW.fee)<>'integer' OR NEW.fee<0
    OR NEW.amount+NEW.fee>500000000 OR (NEW.kind='refund' AND NEW.fee<>0)
    OR (NEW.account='bank')<>(NEW.bank_ref IS NOT NULL)
    OR EXISTS(SELECT 1 FROM kb_cash_audit WHERE org=NEW.org AND id=NEW.id)
    OR EXISTS(SELECT 1 FROM kb_fin_event WHERE org=NEW.org AND id=NEW.id)
    OR EXISTS(SELECT 1 FROM kb_cash_book WHERE org=NEW.org AND bank_ref=NEW.bank_ref)
    OR NOT EXISTS(SELECT 1 FROM kb_fin_member_access m WHERE m.org=NEW.org AND m.uid=NEW.actor AND m.role='owner')
    THEN RAISE(ABORT,'PAY_CASH_CONFLICT') END;
  -- A refund is evidence for an earlier principal. It cannot be treated
  -- as a new customer receipt, exceed that principal or refund a bank fee.
  SELECT CASE WHEN NEW.kind='refund' AND NOT EXISTS(
    SELECT 1 FROM kb_pay_event e WHERE e.org=NEW.org AND e.entity=NEW.entity AND e.kind='pay'
     AND e.amount>=(SELECT sum(x.amount) FROM kb_pay_event x
       WHERE x.org=NEW.org AND x.entity=NEW.entity AND x.kind='refund'))
    THEN RAISE(ABORT,'PAY_REFUND_EXCEEDS_PRINCIPAL') END;
  -- A settling transfer is already absent from kb_pay_held at this point.
  -- Other reservations (including a handover to an employee) remain intact.
  SELECT CASE WHEN NEW.kind='pay' AND NOT EXISTS(
     SELECT 1 FROM kb_pay_pocket p WHERE p.org=NEW.org AND p.account=NEW.account AND p.currency='USD'
      AND p.units=p.book AND p.held=p.held_book AND p.units-p.held>=NEW.amount+NEW.fee)
    THEN RAISE(ABORT,'PAY_FUNDS_RESERVED') END;
  SELECT CASE WHEN NEW.kind='refund' AND EXISTS(
     SELECT 1 FROM kb_pay_pocket p WHERE p.org=NEW.org AND p.account=NEW.account AND p.currency='USD'
      AND (p.units<>p.book OR p.units>9007199254740991-NEW.amount))
    THEN RAISE(ABORT,'PAY_CASH_OVERFLOW') END;
  INSERT INTO kb_fin_event(org,id,actor,kind,amount,source,target,note,witness,fingerprint)
   VALUES(NEW.org,NEW.id,NEW.actor,
    CASE WHEN NEW.kind='pay' THEN 'expense' WHEN NEW.account='bank' THEN 'bankReceipt' ELSE 'collect' END,
    NEW.amount+NEW.fee,iif(NEW.kind='pay',NEW.account,NULL),iif(NEW.kind='refund',NEW.account,NULL),
    iif(NEW.kind='pay','Оплата поставщику','Возврат от поставщика'),'iu9',NEW.fingerprint);
  SELECT CASE WHEN NOT EXISTS(SELECT 1 FROM kb_fin_event e
     WHERE e.org=NEW.org AND e.id=NEW.id AND e.witness='iu9' AND e.amount=NEW.amount+NEW.fee)
   THEN RAISE(ABORT,'PAY_LEDGER_CONFLICT') END;
  INSERT INTO kb_cash_book(org,id,currency,native_minor,bank_ref)
    VALUES(NEW.org,NEW.id,'USD',NEW.amount+NEW.fee,NEW.bank_ref);
 END;
-- The supplier's confirmation or cancellation changes the agency's
-- outstanding balance even if no invoice command was issued yet.
CREATE TRIGGER IF NOT EXISTS kb_pay_obligation_tick AFTER INSERT ON kb_supply_log
 WHEN NEW.status IN ('recorded','confirmed','cancelPending','cancelled')
 BEGIN
  INSERT INTO kb_fin_clock(org,revision) VALUES(NEW.agency,1)
   ON CONFLICT(org) DO UPDATE SET revision=revision+1;
 END;
CREATE TRIGGER IF NOT EXISTS kb_pay_tick AFTER INSERT ON kb_pay_event
 WHEN NEW.kind NOT IN ('pay','refund')
 BEGIN
  SELECT CASE WHEN NEW.kind='hold' AND NOT EXISTS(
     SELECT 1 FROM kb_pay_pocket p WHERE p.org=NEW.org AND p.account=NEW.account AND p.currency='USD'
      AND p.held>=NEW.amount+NEW.fee AND p.held<=p.units AND p.book=p.units AND p.held_book=p.held)
    THEN RAISE(ABORT,'PAY_FUNDS_RESERVED') END;
  INSERT INTO kb_fin_clock(org,revision) VALUES(NEW.org,1)
   ON CONFLICT(org) DO UPDATE SET revision=revision+1;
 END;
-- Existing generic commands must preserve reserved balances, including
-- those sent by older clients. USD denomination is checked by the Worker
-- against the same clock before a foreign-currency book entry is written.
CREATE TRIGGER IF NOT EXISTS kb_pay_preserve_hold BEFORE INSERT ON kb_fin_event
 WHEN NEW.kind IN ('expense','settle','refund','handover','deposit','recoverCash')
   AND EXISTS(SELECT 1 FROM kb_pay_held h WHERE h.org=NEW.org AND h.account=NEW.source AND h.held>0
    AND NEW.amount>(SELECT coalesce(sum(p.book-p.held_book),0) FROM kb_pay_pocket p
      WHERE p.org=NEW.org AND p.account=NEW.source))
 BEGIN SELECT RAISE(IGNORE); END;

-- A shared supplier payment can touch several trips. Require a balanced
-- audit covering the last relevant movement on each account for each trip.
-- Track subsequent handovers exactly as the existing cash trace does.
CREATE VIEW IF NOT EXISTS kb_pay_open_checks AS
 WITH RECURSIVE flow(org,departure,account,seq) AS (
  SELECT k.org,k.departure,m.account,e.seq FROM kb_pay_check k JOIN kb_fin_event e
   ON e.org=k.org AND e.id=k.id AND e.witness='iu9' JOIN kb_fin_movement m
   ON m.org=e.org AND m.seq=e.seq
  UNION
  SELECT f.org,f.departure,t.target,t.seq FROM flow f JOIN kb_fin_event t
   ON t.org=f.org AND t.source=f.account AND t.seq>f.seq AND t.kind IN ('accept','deposit','recoverCash')
 ), last_use AS (
  SELECT org,departure,account,max(seq) seq FROM flow GROUP BY org,departure,account
 )
 SELECT org,departure,account FROM kb_cash_open_checks
 UNION
 SELECT f.org,f.departure,f.account FROM last_use f
 LEFT JOIN kb_cash_latest a ON a.org=f.org AND a.account=f.account
 WHERE EXISTS(SELECT 1 FROM kb_fin_pending h WHERE h.org=f.org AND h.source=f.account AND h.kind='handover')
 OR ((a.ordinal IS NULL OR a.balanced=0 OR a.at_seq<f.seq OR EXISTS(
      SELECT 1 FROM kb_fin_event t WHERE t.org=f.org AND t.source=f.account AND t.seq>a.at_seq
       AND t.kind IN ('accept','deposit','recoverCash')))
    AND NOT (EXISTS(SELECT 1 FROM kb_fin_event r WHERE r.org=f.org AND r.kind='recoverCash'
           AND r.source=f.account AND r.seq>=f.seq)
     AND NOT EXISTS(SELECT 1 FROM kb_pay_pocket b WHERE b.org=f.org AND b.account=f.account AND b.units<>0)
     AND NOT EXISTS(SELECT 1 FROM kb_fin_member_access k WHERE k.org=f.org AND k.uid=f.account
       AND (k.role IN ('owner','admin','operator') OR k.cashier=1))));
-- Even older close commands cannot freeze an unresolved supplier balance.
CREATE TRIGGER IF NOT EXISTS kb_pay_block_close BEFORE INSERT ON kb_close_event
 WHEN NEW.action='close' AND (
  EXISTS(SELECT 1 FROM kb_pay_departure p WHERE p.org=NEW.org AND p.departure=NEW.departure
    AND (p.openCount>0 OR p.outstanding<>0))
  OR EXISTS(SELECT 1 FROM kb_pay_open_checks h WHERE h.org=NEW.org AND h.departure=NEW.departure))
 BEGIN SELECT RAISE(IGNORE); END;
