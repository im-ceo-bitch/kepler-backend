-- Master 10. An owner decision is immutable and applies to exactly one departure.
CREATE TABLE IF NOT EXISTS kb_fulfillment_event(
 org TEXT NOT NULL,departure TEXT NOT NULL,revision INTEGER NOT NULL,
 id TEXT NOT NULL CHECK(length(id)=36),actor TEXT NOT NULL REFERENCES kb_people(uid),
 action TEXT NOT NULL CHECK(action IN ('limit','approve','run')),
 fingerprint TEXT NOT NULL CHECK(length(fingerprint)=64),
 payload TEXT NOT NULL CHECK(json_valid(payload)),created INTEGER NOT NULL DEFAULT(unixepoch()),
 PRIMARY KEY(org,departure,revision), UNIQUE(org,id),
 FOREIGN KEY(org,departure) REFERENCES kb_departure_ops(org,departure));
CREATE TRIGGER IF NOT EXISTS kb_fulfillment_fixed BEFORE UPDATE ON kb_fulfillment_event
 BEGIN SELECT RAISE(ABORT,'IMMUTABLE_DECISION'); END;
CREATE TRIGGER IF NOT EXISTS kb_fulfillment_retained BEFORE DELETE ON kb_fulfillment_event
 BEGIN SELECT RAISE(ABORT,'IMMUTABLE_DECISION'); END;
CREATE VIEW IF NOT EXISTS kb_fulfillment_trip AS
 SELECT b.org,b.departure,p.revision AS plan,b.revision AS book,
  json_extract(p.payload,'$.name') AS name,coalesce(s.phase,'planned') AS phase,
  json_extract(b.payload,'$.budgetMinor') AS budgetMinor,json_extract(b.payload,'$.currency') AS currency,
  coalesce((SELECT json_extract(e.payload,'$.limitMinor') FROM kb_fulfillment_event e WHERE e.org=b.org
    AND e.departure=b.departure AND e.action='limit'
    AND e.actor=(SELECT owner FROM kb_org WHERE id=b.org) ORDER BY e.revision DESC LIMIT 1),0) AS limitMinor,
  coalesce((SELECT max(revision) FROM kb_fulfillment_event e WHERE e.org=b.org AND e.departure=b.departure),0) AS decision,
  b.plan_revision=p.revision AND json_extract(p.payload,'$.archived') IS 0 AS valid,
  coalesce(json_extract(p.payload,'$.product.makkahNights'),0)+coalesce(json_extract(p.payload,'$.product.madinahNights'),0) AS nights,
  length(trim(coalesce(json_extract(p.payload,'$.product.mealPlan'),'')))>0 AS meals,
  length(trim(coalesce(json_extract(p.payload,'$.product.ziyaratPlan'),''))||
   trim(coalesce(json_extract(p.payload,'$.product.additionalZiyaratPlan'),'')))>0 AS ziyarat,
  coalesce((SELECT sum(party) FROM kb_active_sale x WHERE x.org=b.org AND x.group_id=b.departure AND x.state='reserved'),0) AS people,
  (SELECT count(*) FROM kb_journey_person x WHERE x.org=b.org AND x.departure=b.departure AND x.group_id IS NOT NULL) assigned,
  (SELECT coalesce(sum(revision),0) FROM kb_supply_log l WHERE l.agency=b.org AND l.departure=b.departure)
  +coalesce(f.revision,0)+coalesce(j.revision,0)+coalesce(s.revision,0) AS changes
 FROM kb_departure_ops b JOIN kb_planning p ON p.org=b.org AND p.id=b.departure AND p.kind='departure'
 LEFT JOIN kb_departure_stage s ON s.org=b.org AND s.departure=b.departure
 LEFT JOIN kb_fin_clock f ON f.org=b.org LEFT JOIN kb_journey_clock j ON j.org=b.org AND j.departure=b.departure
 WHERE json_extract(b.payload,'$.mode')='iumrah';
-- One approval never follows a revised offer, or a new representative.
CREATE VIEW IF NOT EXISTS kb_fulfillment_line AS
 SELECT s.agency org,s.departure,s.id,s.group_id,s.supplier,s.revision,s.status,s.quantity,s.expires,
 json_extract(s.data,'$.spec.component') component,json_extract(s.data,'$.spec.startDay') firstDay,
 json_extract(s.data,'$.spec.endDay') lastDay,json_extract(s.data,'$.quote.unit') unit,
 json_extract(s.data,'$.supplierName') supplierName,json_extract(s.data,'$.quote.title') title,
 json_extract(s.data,'$.reference') reference,json_extract(s.data,'$.quote.currency') currency,
 json_extract(s.data,'$.quote.token') token,json_extract(s.data,'$.quote.totalMinor') totalMinor,
 json_extract(o.data,'$.quote.totalMinor') initialMinor,json_extract(s.data,'$.quote.depositMinor') depositMinor,
 json_extract(s.data,'$.quote.commitmentMinor') commitmentMinor,-- The first invoice is bookkeeping. Only a documented extension may
 -- postpone the balance. The initial deposit stays mandatory.
 max(json_extract(s.data,'$.quote.paymentAt'),coalesce((
   SELECT (json_extract(p.data,'$.dueDay')+1)*86400-10800 FROM kb_pay_billed i
   JOIN kb_pay_latest p ON p.org=i.org AND p.entity=i.invoice
   WHERE i.org=s.agency AND i.order_id=s.id AND i.channel='kepler' AND p.kind='defer'
     AND length(trim(json_extract(p.data,'$.terms')))>0),0)) paymentAt,
 json_extract(s.data,'$.quote.cancelAt') cancelAt,
 coalesce(sc.verified AND sc.enabled AND ac.verified AND ac.enabled AND sc.owner<>ac.owner
 AND sc.name=json_extract(s.data,'$.supplierName') AND ac.name=json_extract(s.data,'$.agencyName'),0) verified,
 coalesce((SELECT sum(i.principal) FROM kb_pay_item i WHERE i.org=s.agency AND i.order_id=s.id AND i.posted),0) paidMinor,
 coalesce((SELECT sum(i.principal) FROM kb_pay_item i WHERE i.org=s.agency AND i.order_id=s.id AND NOT i.posted),0) heldMinor,
 coalesce((SELECT sum(i.fees) FROM kb_pay_item i WHERE i.org=s.agency AND i.order_id=s.id),0) charged,
 (SELECT json_extract(x.value,'$.fee') FROM kb_fulfillment_event e,json_each(e.payload,'$.orders') x
    WHERE e.org=s.agency AND e.departure=s.departure AND e.action='run' AND json_extract(x.value,'$.id')=s.id
    AND json_extract(x.value,'$.token')=json_extract(s.data,'$.quote.token') LIMIT 1) feeCap,
 EXISTS(SELECT 1 FROM kb_fulfillment_event e WHERE e.org=s.agency AND e.departure=s.departure AND e.action='approve'
    AND e.actor=ac.owner AND json_extract(e.payload,'$.orderID')=s.id
    AND json_extract(e.payload,'$.token')=json_extract(s.data,'$.quote.token')) AS approved
 FROM kb_supply_order s JOIN kb_supply_log o ON o.id=s.id AND o.revision=1
 JOIN kb_departure_ops b ON b.org=s.agency AND b.departure=s.departure
 JOIN kb_supplier_company ac ON ac.id=s.agency LEFT JOIN kb_supplier_company sc ON sc.id=s.supplier
 WHERE json_extract(b.payload,'$.mode')='iumrah' AND s.status NOT IN ('rejected','cancelled','expired');
CREATE VIEW IF NOT EXISTS kb_fulfillment_task AS
 SELECT b.org,b.departure,g.group_id,t.value->>'component' component,
  t.value->>'dueDay' dueDay,t.value->>'serviceDay' serviceDay,m.uid,
  coalesce(nullif(trim(p.display_name),''),nullif(trim(p.first_name||' '||p.last_name),''),
  (SELECT email_normalized FROM iumrah_client_account_emails WHERE pilgrim_id=p.id AND verified_at IS NOT NULL LIMIT 1),
  CASE WHEN m.role='owner' THEN 'Владелец' ELSE 'Сотрудник' END) AS label
 FROM kb_departure_ops b JOIN kb_journey_groups g ON g.org=b.org AND g.departure=b.departure
 JOIN json_each(b.payload,'$.tasks') t
 LEFT JOIN kb_departure_member m ON m.org=b.org AND m.uid=t.value->>'assigneeID' AND m.token=t.value->>'memberToken'
 LEFT JOIN kb_people u ON u.uid=m.uid LEFT JOIN pilgrims p ON p.id=u.pid
 WHERE b.payload->>'mode'='iumrah' AND t.value->>'route'='iumrah'
 AND (t.value->>'groupID'=g.group_id OR (t.value->>'groupID' IS NULL AND t.value->>'component'<>'guide'));
-- Seats on a return flight cannot make up for missing outbound seats.
-- Master 07 quotes rooms per night. Cap their occupancy using the dated
-- room mix. Without a room mix count at most one traveler per booked room.
CREATE VIEW IF NOT EXISTS kb_fulfillment_coverage AS
 WITH slots AS (
  SELECT s.agency org,s.departure,s.group_id,s.data->>'$.spec.component' component,
   (s.data->>'$.spec.startDay')+j.key serviceDay,
   sum(CASE s.data->>'$.quote.unit' WHEN 'person' THEN s.quantity WHEN 'group' THEN 1000 ELSE 0 END) seats,
   sum(CASE WHEN s.data->>'$.quote.unit'='room_night' THEN s.quantity ELSE 0 END) rooms
  FROM kb_supply_order s,json_each(s.data,'$.quote.days') j
  WHERE s.status='confirmed' AND s.supplier IS NOT NULL AND length(trim(s.data->>'reference'))>0
  GROUP BY s.agency,s.departure,s.group_id,component,serviceDay
 ), sizes AS (
  SELECT p.org,p.id departure,r.value->>'quad' q,r.value->>'triple' t,r.value->>'twin' w,r.value->>'single' a
  FROM kb_planning p,json_each(p.payload,'$.capacityPlan') r
  WHERE p.kind='departure' AND r.key IN ('makkah','madinah')
   AND json_extract(p.payload,'$.product.'||r.key||'Nights')>0
 )
 SELECT s.org,s.departure,s.group_id,s.component,s.serviceDay,
  CASE WHEN s.component='hotel' THEN coalesce((SELECT min(min(s.rooms,m.q+m.t+m.w+m.a)
   +min(s.rooms,m.q+m.t+m.w)+min(s.rooms,m.q+m.t)+min(s.rooms,m.q))
   FROM sizes m WHERE m.org=s.org AND m.departure=s.departure),s.rooms) ELSE s.seats END AS capacity
 FROM slots s;
CREATE VIEW IF NOT EXISTS kb_fulfillment_service AS
 WITH kinds AS (SELECT value AS component FROM json_each('["flight","hotel","visa","transfer","guide","meal","ziyarat","other"]')),
 assignments AS (
  SELECT org,departure,group_id,component,min(dueDay) dueDay,
   CASE WHEN count(uid)=count(*) THEN min(label) END AS assignee
  FROM kb_fulfillment_task GROUP BY org,departure,group_id,component
 ), cap AS (
  SELECT org,departure,group_id,component,count(*) days,min(capacity) capacity FROM kb_fulfillment_coverage
  GROUP BY org,departure,group_id,component
 )
 SELECT g.org,g.departure,g.group_id,g.name groupName,g.assigned people,k.component,t.assignee,t.dueDay,
  CASE WHEN (k.component='hotel' AND coalesce(c.days,0)<d.nights)
   OR EXISTS(SELECT 1 FROM kb_fulfillment_task x WHERE x.org=g.org AND x.departure=g.departure
     AND x.group_id=g.group_id AND x.component=k.component AND NOT EXISTS(
       SELECT 1 FROM kb_fulfillment_coverage v WHERE v.org=x.org AND v.departure=x.departure
       AND v.group_id=x.group_id AND v.component=x.component AND v.serviceDay=x.serviceDay))
   THEN 0 ELSE min(g.seats,coalesce(c.capacity,0)) END AS covered
 FROM kb_fulfillment_trip d JOIN kb_journey_groups g ON g.org=d.org AND g.departure=d.departure
 CROSS JOIN kinds k LEFT JOIN assignments t ON t.org=g.org AND t.departure=g.departure AND t.group_id=g.group_id AND t.component=k.component
 LEFT JOIN cap c ON c.org=g.org AND c.departure=g.departure AND c.group_id=g.group_id AND c.component=k.component
 WHERE k.component IN ('flight','hotel','visa','transfer','guide') OR (k.component='meal' AND d.meals)
 OR (k.component='ziyarat' AND d.ziyarat) OR t.component IS NOT NULL
 OR EXISTS(SELECT 1 FROM kb_supply_order s WHERE s.agency=g.org AND s.departure=g.departure AND s.group_id=g.group_id
 AND s.status NOT IN ('expired','cancelled','rejected') AND s.data->>'$.spec.component'=k.component);
CREATE VIEW IF NOT EXISTS kb_fulfillment_proof AS
 SELECT g.org,g.departure,g.group_id,g.component,
  json_group_array(json_array(s.id,s.revision,s.supplier,s.reference) ORDER BY s.id) AS proof
 FROM kb_fulfillment_service g JOIN kb_fulfillment_line s ON s.org=g.org AND s.departure=g.departure
  AND s.group_id=g.group_id AND s.component=g.component
 WHERE g.assignee IS NOT NULL AND g.covered>=max(g.people,1)
 GROUP BY g.org,g.departure,g.group_id,g.component
 HAVING min(CASE WHEN s.status='confirmed' AND s.verified AND length(trim(s.reference))>0
   AND s.feeCap IS NOT NULL AND s.currency='USD' THEN 1 ELSE 0 END)=1;
CREATE VIEW IF NOT EXISTS kb_fulfillment_gate AS
 SELECT t.org,t.departure,t.changes+t.decision revision,
  t.valid AND t.people>0 AND t.people=t.assigned AND t.currency='USD' AND t.limitMinor>0 AND t.limitMinor<=t.budgetMinor
  AND NOT EXISTS(SELECT 1 FROM kb_fulfillment_service s LEFT JOIN kb_fulfillment_proof p
   ON p.org=s.org AND p.departure=s.departure AND p.group_id=s.group_id AND p.component=s.component
   WHERE s.org=t.org AND s.departure=t.departure AND s.people>0 AND p.proof IS NULL)
  AND NOT EXISTS(SELECT 1 FROM kb_fulfillment_line x WHERE x.org=t.org AND x.departure=t.departure AND
    (x.status<>'confirmed' OR NOT x.verified OR x.feeCap IS NULL OR x.heldMinor>0
    OR x.paidMinor<iif(x.paymentAt<=unixepoch(),x.totalMinor,x.depositMinor)))
  AND coalesce((SELECT sum(s.totalMinor+max(s.feeCap,s.charged)) FROM kb_fulfillment_line s WHERE s.org=t.org AND s.departure=t.departure),0)<=t.limitMinor AS ready
 FROM kb_fulfillment_trip t;

-- A grant lists the precise offer revisions selected by the engine. Committing
-- it submits the set in a single write. An exception rolls the entire run back.
CREATE TRIGGER IF NOT EXISTS kb_fulfillment_submit AFTER INSERT ON kb_fulfillment_event
 WHEN NEW.action='run'
 BEGIN
  INSERT INTO kb_supply_log(id,revision,org,actor,command,action,fingerprint,agency,supplier,
    departure,group_id,listing,contract,quantity,status,expires,data)
  SELECT o.id,o.revision+1,NEW.org,NEW.actor,j.value->>'command','submit',NEW.fingerprint,
    o.agency,o.supplier,o.departure,o.group_id,o.listing,o.contract,o.quantity,'pending',o.expires,
    json_set(o.data,'$.status','pending','$.revision',o.revision+1,'$.changed',unixepoch(),
      '$.events[#]',json_object('action','submit','org',NEW.org,'created',unixepoch(),'reference',NULL,'tariffMinor',NULL))
  FROM json_each(NEW.payload,'$.orders') j JOIN kb_supply_order o ON o.id=j.value->>'id'
  WHERE o.agency=NEW.org AND o.departure=NEW.departure AND o.revision=j.value->>'revision'
    AND o.status IN ('held','quoted') AND o.expires>unixepoch() AND o.data->>'$.quote.token'=j.value->>'token';
  SELECT CASE WHEN changes()<>json_array_length(NEW.payload,'$.orders') THEN RAISE(ABORT,'FULFILLMENT_CHANGED') END;
 END;
-- A legacy client cannot pass off a manual receipt as managed service or
-- circumvent the owner's ceiling via the generic Submit action.
CREATE TRIGGER IF NOT EXISTS kb_fulfillment_order_guard BEFORE INSERT ON kb_supply_log
 WHEN NEW.action IN ('record','submit','confirm') AND EXISTS(
   SELECT 1 FROM kb_departure_ops b WHERE b.org=NEW.agency AND b.departure=NEW.departure AND b.payload->>'mode'='iumrah')
 AND (NEW.action='record' OR NOT EXISTS(
  SELECT 1 FROM kb_fulfillment_event e,json_each(e.payload,'$.orders') j
   WHERE e.org=NEW.agency AND e.departure=NEW.departure AND e.action='run' AND j.value->>'id'=NEW.id
    AND j.value->>'token'=NEW.data->>'$.quote.token' AND (NEW.action='confirm' OR j.value->>'command'=NEW.command)))
 BEGIN SELECT RAISE(IGNORE); END;
-- Changing the mode around live commitments would invalidate both the
-- spending decision and the provenance of documents already issued.
CREATE TRIGGER IF NOT EXISTS kb_fulfillment_mode_guard BEFORE UPDATE OF payload ON kb_departure_ops
 WHEN (OLD.payload->>'mode'='iumrah' OR NEW.payload->>'mode'='iumrah') AND
 (OLD.payload->>'mode' IS NOT NEW.payload->>'mode' OR OLD.payload->>'currency' IS NOT NEW.payload->>'currency')
 AND EXISTS(SELECT 1 FROM kb_supply_order s WHERE s.agency=OLD.org AND s.departure=OLD.departure
    AND s.status NOT IN ('cancelled','expired','rejected'))
 BEGIN SELECT RAISE(IGNORE); END;
-- A fee split across installments may cost more than the initial estimate.
-- Stop before reserving or applying the extra amount, never after an external debit.
CREATE TRIGGER IF NOT EXISTS kb_fulfillment_spending_guard AFTER INSERT ON kb_pay_event
 WHEN NEW.kind IN ('hold','allocate') AND EXISTS(
   SELECT 1 FROM kb_fulfillment_trip d JOIN kb_fulfillment_line s ON s.org=d.org AND s.departure=d.departure
   JOIN json_each(NEW.data,'$.allocations') j ON j.value->>'orderID'=s.id
   WHERE d.org=NEW.org AND (s.feeCap IS NULL OR s.verified IS NOT 1 OR NOT d.valid OR
     (SELECT sum(x.totalMinor+max(x.feeCap,x.charged)) FROM kb_fulfillment_line x
      WHERE x.org=d.org AND x.departure=d.departure AND x.status IN ('pending','confirmed','cancelPending'))
         >min(d.limitMinor,d.budgetMinor)))
 BEGIN SELECT RAISE(ABORT,'PAY_LEDGER_MANAGED_LIMIT'); END;

-- Master 10. Individual document authority. The order set and traveler are
-- resolved by the server inside the publishing transaction. No passport,
-- contact detail or extra copy of the PDF goes into this binding.
CREATE TABLE IF NOT EXISTS kb_fulfillment_doc_pin(
 org TEXT NOT NULL,sale TEXT NOT NULL,slot INTEGER NOT NULL,kind TEXT NOT NULL,
 version INTEGER NOT NULL,group_id TEXT NOT NULL,traveler_version INTEGER NOT NULL,
 proof TEXT NOT NULL CHECK(length(proof)>0),retired INTEGER NOT NULL DEFAULT 0 CHECK(retired IN (0,1)),
 PRIMARY KEY(org,sale,slot,kind,version),
 FOREIGN KEY(org,sale,slot,kind) REFERENCES kb_journey_document(org,sale,slot,kind) ON DELETE CASCADE
);
CREATE VIEW IF NOT EXISTS kb_fulfillment_eligible AS
 SELECT s.org,s.group_id AS departure,s.id AS sale,t.slot,t.revision AS traveler_version,
    x.group_id,f.proof,CASE f.component WHEN 'flight' THEN 'ticket'
      WHEN 'hotel' THEN 'voucher' WHEN 'visa' THEN 'visa' END AS kind
 FROM kb_active_sale s JOIN kb_active_traveler t ON t.org=s.org AND t.sale=s.id
 JOIN kb_journey_person x ON x.org=s.org AND x.departure=s.group_id AND x.sale=s.id AND x.slot=t.slot
 JOIN kb_departure_ops b ON b.org=x.org AND b.departure=x.departure
 JOIN kb_journey_current j ON j.org=x.org AND j.departure=x.departure
 JOIN kb_scan_event e ON e.org=t.org AND e.sale=t.sale AND e.slot=t.slot AND e.revision=t.revision AND e.kind='verified'
 JOIN kb_fulfillment_proof f ON f.org=x.org AND f.departure=x.departure AND f.group_id=x.group_id
 WHERE s.state='reserved' AND t.slot BETWEEN 1 AND s.party AND json_extract(b.payload,'$.mode')='iumrah'
  AND EXISTS(SELECT 1 FROM json_each(b.payload,'$.groups') g WHERE json_extract(g.value,'$.id')=x.group_id)
  AND f.component IN ('flight','hotel','visa') AND length(f.proof)>0;
-- All reads use the same eligibility test. Older unbound PDFs never become
-- valid by creating a supplier order after the fact. Only a fresh upload can
-- bind a traveler to a new proof. Ciphertext is excluded from all projections.
CREATE VIEW IF NOT EXISTS kb_fulfillment_document AS
 SELECT d.org,d.departure,d.sale,d.slot,d.kind,d.version,d.pages,d.issued_at,d.editor
 FROM kb_journey_document d JOIN kb_departure_ops b ON b.org=d.org AND b.departure=d.departure
 LEFT JOIN kb_fulfillment_doc_pin p ON p.org=d.org AND p.sale=d.sale AND p.slot=d.slot
    AND p.kind=d.kind AND p.version=d.version
 WHERE CASE WHEN json_extract(b.payload,'$.mode')='iumrah' THEN
    p.retired=0 AND EXISTS(SELECT 1 FROM kb_fulfillment_eligible e
      WHERE e.org=d.org AND e.sale=d.sale AND e.slot=d.slot AND e.kind=d.kind AND e.departure=d.departure
       AND e.traveler_version=p.traveler_version AND e.group_id=p.group_id AND e.proof=p.proof)
   ELSE p.version IS NULL END;
CREATE VIEW IF NOT EXISTS kb_fulfillment_doc_notice AS
 SELECT r.attempt,r.org,r.sale FROM kb_connect_doc_ref r JOIN kb_fulfillment_document d
 ON d.org=r.org AND d.sale=r.sale AND d.slot=r.slot AND d.kind=r.kind AND d.version=r.version;
-- Resolve the posting guard again under the writer lock, including on old
-- clients. Replacing a quarantined file records the ordinary revoke event
-- (which also retires its queued notifications) before issuing the next PDF.
CREATE TRIGGER IF NOT EXISTS kb_fulfillment_guard_doc BEFORE INSERT ON kb_journey_document
 BEGIN
  SELECT CASE WHEN EXISTS(SELECT 1 FROM kb_departure_stage s WHERE s.org=NEW.org AND s.departure=NEW.departure
    AND s.phase IN ('returned','closed')) THEN RAISE(IGNORE) END;
  SELECT CASE WHEN EXISTS(SELECT 1 FROM kb_departure_ops b WHERE b.org=NEW.org AND b.departure=NEW.departure
    AND json_extract(b.payload,'$.mode')='iumrah')
   AND NOT EXISTS(SELECT 1 FROM kb_fulfillment_eligible e WHERE e.org=NEW.org AND e.departure=NEW.departure
    AND e.sale=NEW.sale AND e.slot=NEW.slot AND e.kind=NEW.kind) THEN RAISE(IGNORE) END;
  INSERT INTO kb_journey_document_log(org,departure,sale,slot,kind,version,action,actor)
   SELECT d.org,d.departure,d.sale,d.slot,d.kind,d.version,'revoke',NEW.editor
   FROM kb_journey_document d WHERE d.org=NEW.org AND d.sale=NEW.sale AND d.slot=NEW.slot AND d.kind=NEW.kind
    AND d.version<NEW.version AND NOT EXISTS(SELECT 1 FROM kb_fulfillment_document v
      WHERE v.org=d.org AND v.sale=d.sale AND v.slot=d.slot AND v.kind=d.kind AND v.version=d.version);
 END;
CREATE TRIGGER IF NOT EXISTS kb_fulfillment_bind_doc AFTER INSERT ON kb_journey_document
 WHEN EXISTS(SELECT 1 FROM kb_departure_ops b WHERE b.org=NEW.org AND b.departure=NEW.departure
    AND json_extract(b.payload,'$.mode')='iumrah')
 BEGIN
  INSERT INTO kb_fulfillment_doc_pin(org,sale,slot,kind,version,group_id,traveler_version,proof)
   SELECT NEW.org,NEW.sale,NEW.slot,NEW.kind,NEW.version,e.group_id,e.traveler_version,e.proof
   FROM kb_fulfillment_eligible e WHERE e.org=NEW.org AND e.departure=NEW.departure
     AND e.sale=NEW.sale AND e.slot=NEW.slot AND e.kind=NEW.kind;
  SELECT CASE WHEN changes()<>1 THEN RAISE(ABORT,'FULFILLMENT_DOC_CHANGED') END;
 END;
-- Moving a person back to a former group must not reactivate an old file.
CREATE TRIGGER IF NOT EXISTS kb_fulfillment_doc_move AFTER UPDATE OF group_id ON kb_journey_person
 WHEN OLD.group_id IS NOT NEW.group_id
 BEGIN
  UPDATE kb_fulfillment_doc_pin SET retired=1 WHERE org=OLD.org AND sale=OLD.sale AND slot=OLD.slot;
 END;
CREATE TRIGGER IF NOT EXISTS kb_fulfillment_doc_identity AFTER UPDATE OF data,revision ON kb_active_traveler
 WHEN (NEW.revision<>OLD.revision OR NEW.data<>OLD.data) AND EXISTS(
   SELECT 1 FROM kb_journey_person x JOIN kb_departure_ops b ON b.org=x.org AND b.departure=x.departure
    WHERE x.org=OLD.org AND x.sale=OLD.sale AND x.slot=OLD.slot AND json_extract(b.payload,'$.mode')='iumrah')
 BEGIN
  UPDATE kb_fulfillment_doc_pin SET retired=1 WHERE org=OLD.org AND sale=OLD.sale AND slot=OLD.slot;
  UPDATE kb_journey_clock SET revision=revision+1 WHERE org=OLD.org AND departure IN
    (SELECT x.departure FROM kb_journey_person x WHERE x.org=OLD.org AND x.sale=OLD.sale AND x.slot=OLD.slot);
 END;
-- A confirmation, changed order or cancellation invalidates a stale editor
-- without causing an extra request on every tab change.
CREATE TRIGGER IF NOT EXISTS kb_fulfillment_doc_order AFTER INSERT ON kb_supply_log
 WHEN json_extract(NEW.data,'$.spec.component') IN ('flight','hotel','visa')
 AND EXISTS(SELECT 1 FROM kb_departure_ops b WHERE b.org=NEW.agency AND b.departure=NEW.departure
    AND json_extract(b.payload,'$.mode')='iumrah')
 BEGIN
  INSERT INTO kb_journey_clock(org,departure,revision) VALUES(NEW.agency,NEW.departure,1)
   ON CONFLICT(org,departure) DO UPDATE SET revision=revision+1;
 END;
-- The periodic journey clock must also pick up a supplier losing its
-- verification. The file and delivery checks always re-evaluate the proof.
CREATE VIEW IF NOT EXISTS kb_fulfillment_doc_party AS
 SELECT l.agency AS org,l.departure,l.supplier
 FROM kb_supply_log l JOIN kb_departure_ops b ON b.org=l.agency AND b.departure=l.departure
 WHERE json_extract(b.payload,'$.mode')='iumrah' AND l.action='confirm'
   AND json_extract(l.data,'$.spec.component') IN ('flight','hotel','visa');
CREATE TRIGGER IF NOT EXISTS kb_fulfillment_doc_org AFTER UPDATE OF name,owner,legal ON kb_org
 WHEN OLD.name IS NOT NEW.name OR OLD.owner IS NOT NEW.owner OR OLD.legal IS NOT NEW.legal
 BEGIN
  UPDATE kb_journey_clock SET revision=revision+1 WHERE (org,departure) IN
    (SELECT org,departure FROM kb_fulfillment_doc_party WHERE org=NEW.id OR supplier=NEW.id);
 END;
CREATE TRIGGER IF NOT EXISTS kb_fulfillment_doc_review AFTER UPDATE OF status ON kb_company_verification
 WHEN OLD.status IS NOT NEW.status
 BEGIN
  UPDATE kb_journey_clock SET revision=revision+1 WHERE (org,departure) IN
    (SELECT org,departure FROM kb_fulfillment_doc_party WHERE org=NEW.org OR supplier=NEW.org);
 END;
CREATE TRIGGER IF NOT EXISTS kb_fulfillment_doc_registry AFTER INSERT ON kb_company_verification
 BEGIN
  UPDATE kb_journey_clock SET revision=revision+1 WHERE (org,departure) IN
    (SELECT org,departure FROM kb_fulfillment_doc_party WHERE org=NEW.org OR supplier=NEW.org);
 END;

-- A managed run cannot be converted to manual while the team is assembling
-- or in transit. Only the owner may explicitly reopen preparation, retaining
-- the complete immutable order and payment history.
CREATE TRIGGER IF NOT EXISTS kb_fulfillment_keep_live_mode BEFORE UPDATE OF payload ON kb_departure_ops
 WHEN json_extract(OLD.payload,'$.mode')='iumrah' AND json_extract(NEW.payload,'$.mode') IS NOT 'iumrah'
 AND EXISTS(SELECT 1 FROM kb_departure_stage s WHERE s.org=OLD.org AND s.departure=OLD.departure
             AND s.phase<>'planned')
 BEGIN SELECT RAISE(IGNORE); END;

-- This guard also protects requests racing a role change, a document
-- revocation, a new booking, an expired confirmation or a currency change.
-- The Worker separately decrypts and validates meeting details under its
-- journey clock. Attendance is collected after assembly begins.
CREATE TRIGGER IF NOT EXISTS kb_fulfillment_assemble BEFORE INSERT ON kb_close_event
 WHEN NEW.action IN ('gather','depart') AND EXISTS(
  SELECT 1 FROM kb_departure_ops b WHERE b.org=NEW.org AND b.departure=NEW.departure
    AND json_extract(b.payload,'$.mode')='iumrah')
 BEGIN
  SELECT CASE WHEN NOT EXISTS(
    SELECT 1 FROM kb_departure_stage s
    JOIN kb_departure_member m ON m.org=s.org AND m.uid=NEW.actor AND m.manager=1
    JOIN kb_journey_current j ON j.org=s.org AND j.departure=s.departure
    WHERE s.org=NEW.org AND s.departure=NEW.departure AND s.revision+1=NEW.revision
     AND ((s.phase='planned' AND NEW.action='gather' AND NEW.phase='gathering')
       OR (s.phase='gathering' AND NEW.action='depart' AND NEW.phase='departed')))
    THEN RAISE(IGNORE) END;
  SELECT CASE WHEN NOT EXISTS(
    SELECT 1 FROM kb_fulfillment_gate k WHERE k.org=NEW.org AND k.departure=NEW.departure AND k.ready=1)
    OR EXISTS(SELECT 1 FROM kb_supply_order o WHERE o.agency=NEW.org AND o.departure=NEW.departure
       AND o.status IN ('held','pending','requested','quoted','cancelPending'))
    THEN RAISE(IGNORE) END;
  SELECT CASE WHEN EXISTS(
    SELECT 1 FROM kb_departure_ops b,json_each(b.payload,'$.tasks') t
     WHERE b.org=NEW.org AND b.departure=NEW.departure AND (
       json_extract(t.value,'$.route') IS NOT 'iumrah' OR json_extract(t.value,'$.status') IS NOT 'done'
       OR NOT EXISTS(SELECT 1 FROM kb_departure_member m WHERE m.org=b.org
          AND m.uid=json_extract(t.value,'$.assigneeID') AND m.token=json_extract(t.value,'$.memberToken')
          AND (m.manager=1 OR m.role='operator' OR (m.cashier=1 AND json_extract(t.value,'$.component')='cash')
             OR (m.guide=1 AND json_extract(t.value,'$.component')='guide')))))
    THEN RAISE(IGNORE) END;
  SELECT CASE WHEN NOT EXISTS(
    SELECT 1 FROM kb_active_sale s WHERE s.org=NEW.org AND s.group_id=NEW.departure AND s.state='reserved')
   OR EXISTS(SELECT 1 FROM kb_active_sale s WHERE s.org=NEW.org AND s.group_id=NEW.departure AND s.state='reserved'
    AND s.party<>(SELECT count(*) FROM kb_journey_roster r WHERE r.org=s.org AND r.id=s.id
      AND r.departure=s.group_id AND r.slot BETWEEN 1 AND s.party AND r.verified=1 AND r.issue IS NULL
      AND (NEW.action='gather' OR r.attendance='present')
      AND EXISTS(SELECT 1 FROM kb_journey_schedule g WHERE g.org=r.org AND g.departure=r.departure
         AND g.group_id=r.group_id AND g.binding IS NOT NULL AND g.details IS NOT NULL AND g.assigned<=g.seats)))
   THEN RAISE(IGNORE) END;
  -- Eligible PDFs are keyed by (org,sale,slot,kind), restricted to current
  -- traveler revisions and the exact set of confirmed orders for the group.
  SELECT CASE WHEN (SELECT count(*) FROM kb_fulfillment_document d
     WHERE d.org=NEW.org AND d.departure=NEW.departure)
    <> (SELECT 3*sum(s.party) FROM kb_active_sale s
        WHERE s.org=NEW.org AND s.group_id=NEW.departure AND s.state='reserved')
   THEN RAISE(IGNORE) END;
 END;
CREATE TRIGGER IF NOT EXISTS kb_fulfillment_regroup BEFORE INSERT ON kb_close_event
 WHEN NEW.action='reopen' AND NEW.phase='planned' AND NOT EXISTS(
   SELECT 1 FROM kb_departure_stage s JOIN kb_departure_ops b ON b.org=s.org AND b.departure=s.departure
   JOIN kb_departure_member m ON m.org=s.org AND m.uid=NEW.actor AND m.role='owner' AND m.manager=1
   WHERE s.org=NEW.org AND s.departure=NEW.departure AND s.revision+1=NEW.revision
    AND s.phase='gathering' AND json_extract(b.payload,'$.mode')='iumrah')
 BEGIN SELECT RAISE(IGNORE); END;
