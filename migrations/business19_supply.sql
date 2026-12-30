-- Master 07. Date boundaries are integer days in the same local calendar
-- as the Business departure plan (UTC+03:00). Keep all order clocks UTC.
CREATE VIEW IF NOT EXISTS kb_supply_departure AS
 SELECT p.org,p.id departure,p.revision planRevision,b.revision bookRevision,
  json_extract(p.payload,'$.name') AS title,
  CAST((json_extract(p.payload,'$.startDate')+978318000)/86400 AS INTEGER) AS startDay,
  CAST((json_extract(p.payload,'$.endDate')+978318000)/86400 AS INTEGER) AS endDay,
  json_extract(b.payload,'$.groups') AS groups,
  json_extract(b.payload,'$.mode') AS mode
 FROM kb_planning p JOIN kb_departure_ops b ON b.org=p.org AND b.departure=p.id AND b.plan_revision=p.revision
 WHERE p.kind='departure' AND json_extract(p.payload,'$.archived') IS 0
   AND NOT EXISTS(SELECT 1 FROM kb_departure_stage s WHERE s.org=p.org AND s.departure=p.id
     AND s.phase IN ('departed','returned','closed'));

-- Every edition of a resource shares one stock identity. Retiring a SKU
-- does not let another listing reuse it and sell the same live stock twice.
CREATE TABLE IF NOT EXISTS kb_supply_catalog(
 seq INTEGER PRIMARY KEY AUTOINCREMENT,
 id TEXT NOT NULL CHECK(length(id)=36),
 revision INTEGER NOT NULL CHECK(revision BETWEEN 1 AND 1000000000),
 supplier TEXT NOT NULL REFERENCES kb_org(id),
 actor TEXT NOT NULL REFERENCES kb_people(uid),
 fingerprint TEXT NOT NULL CHECK(length(fingerprint)=64),
 data TEXT NOT NULL CHECK(json_valid(data) AND length(CAST(data AS BLOB))<=32768),
 created INTEGER NOT NULL DEFAULT(unixepoch()),
 UNIQUE(id,revision),
 CHECK(json_extract(data,'$.id') IS id AND json_extract(data,'$.supplier') IS supplier
   AND json_extract(data,'$.revision') IS revision)
);
CREATE INDEX IF NOT EXISTS kb_supply_supplier_catalog ON kb_supply_catalog(supplier,seq);
CREATE UNIQUE INDEX IF NOT EXISTS kb_supply_one_code ON kb_supply_catalog(
 supplier,upper(json_extract(data,'$.code'))) WHERE revision=1;
CREATE TRIGGER IF NOT EXISTS kb_supply_listing_keep BEFORE UPDATE ON kb_supply_catalog
 BEGIN SELECT RAISE(ABORT,'IMMUTABLE_SUPPLY_LISTING'); END;
CREATE TRIGGER IF NOT EXISTS kb_supply_listing_retain BEFORE DELETE ON kb_supply_catalog
 BEGIN SELECT RAISE(ABORT,'IMMUTABLE_SUPPLY_LISTING'); END;
CREATE VIEW IF NOT EXISTS kb_supply_stock AS
 SELECT s.seq,s.id,s.supplier,s.revision,s.data FROM kb_supply_catalog s
 WHERE NOT EXISTS(SELECT 1 FROM kb_supply_catalog n WHERE n.id=s.id AND n.revision>s.revision);

-- One committed row per command. Both the caller's command UUID and the
-- order revision are unique. New states never edit a previously quoted price.
CREATE TABLE IF NOT EXISTS kb_supply_log(
 seq INTEGER PRIMARY KEY AUTOINCREMENT,
 id TEXT NOT NULL CHECK(length(id)=36),
 revision INTEGER NOT NULL CHECK(revision BETWEEN 1 AND 64),
 org TEXT NOT NULL REFERENCES kb_org(id),actor TEXT NOT NULL REFERENCES kb_people(uid),
 command TEXT NOT NULL CHECK(length(command)=36),
 action TEXT NOT NULL CHECK(action IN ('hold','request','record','quote','submit','confirm','reject',
    'cancel','approveCancel','refuseCancel')),
 fingerprint TEXT NOT NULL CHECK(length(fingerprint)=64),
 agency TEXT NOT NULL REFERENCES kb_org(id),supplier TEXT REFERENCES kb_org(id),
 departure TEXT NOT NULL,group_id TEXT NOT NULL,listing TEXT,contract TEXT,
 quantity INTEGER NOT NULL CHECK(quantity BETWEEN 1 AND 1000),
 status TEXT NOT NULL CHECK(status IN ('held','requested','recorded','quoted','pending',
    'confirmed','rejected','cancelled','cancelPending')),
 expires INTEGER,
 data TEXT NOT NULL CHECK(json_valid(data) AND length(CAST(data AS BLOB))<=131072),
 created INTEGER NOT NULL DEFAULT(unixepoch()),
 FOREIGN KEY(agency,departure) REFERENCES kb_departure_ops(org,departure),
 UNIQUE(id,revision), UNIQUE(org,command), UNIQUE(id,command),
 CHECK(org=agency OR org IS supplier),
 CHECK((supplier IS NULL)=(listing IS NULL) AND agency IS NOT supplier),
 CHECK((action IN ('hold','request','record'))=(revision=1) AND (revision>1 OR command=id)),
 CHECK(status NOT IN ('held','requested','quoted','pending') OR expires IS NOT NULL),
 CHECK(json_extract(data,'$.id') IS id AND json_extract(data,'$.agency') IS agency
   AND json_extract(data,'$.supplier') IS supplier AND json_extract(data,'$.revision') IS revision
   AND json_extract(data,'$.status') IS status)
);
CREATE INDEX IF NOT EXISTS kb_supply_agency ON kb_supply_log(agency,seq);
CREATE INDEX IF NOT EXISTS kb_supply_supplier ON kb_supply_log(supplier,seq);
CREATE INDEX IF NOT EXISTS kb_supply_book ON kb_supply_log(agency,departure,group_id);
CREATE INDEX IF NOT EXISTS kb_supply_inventory ON kb_supply_log(listing,id,revision);
CREATE INDEX IF NOT EXISTS kb_supply_entitlement ON kb_supply_log(agency,contract,id,revision);
CREATE TRIGGER IF NOT EXISTS kb_supply_order_keep BEFORE UPDATE ON kb_supply_log
 BEGIN SELECT RAISE(ABORT,'IMMUTABLE_SUPPLY_ORDER'); END;
CREATE TRIGGER IF NOT EXISTS kb_supply_order_retain BEFORE DELETE ON kb_supply_log
 BEGIN SELECT RAISE(ABORT,'IMMUTABLE_SUPPLY_ORDER'); END;

-- Time is read at query/commit, so expiration never depends on cron jobs.
-- A requested cancellation continues to occupy inventory until approved.
CREATE VIEW IF NOT EXISTS kb_supply_order AS
 SELECT l.id,l.seq,l.agency,l.supplier,l.revision,l.departure,l.group_id,l.listing,l.contract,l.quantity,l.expires,
  CASE WHEN l.status IN ('held','requested','quoted','pending') AND l.expires<=unixepoch()
    THEN 'expired' ELSE l.status END status,
  CASE WHEN l.status IN ('held','requested','quoted','pending') AND l.expires<=unixepoch()
    THEN json_set(l.data,'$.status','expired') ELSE l.data END data
 FROM kb_supply_log l
 WHERE NOT EXISTS(SELECT 1 FROM kb_supply_log n WHERE n.id=l.id AND n.revision>l.revision);

-- One row per occupied night or service day. Never expose the other
-- agency's order to a buyer. Contract quotas are shared across resource
-- codes and revisions. Explicit, separately priced extras use physical stock
-- but do not spend a second time from the agency's signed allotment.
CREATE VIEW IF NOT EXISTS kb_supply_use AS
 SELECT l.listing,l.agency,l.contract,
        json_extract(l.data,'$.spec.startDay')+n.key AS day,l.quantity
 FROM kb_supply_log l JOIN json_each(l.data,'$.quote.days') n
 WHERE (l.status IN ('confirmed','recorded','cancelPending')
     OR (l.status IN ('held','quoted','pending') AND l.expires>unixepoch()))
   AND NOT EXISTS(SELECT 1 FROM kb_supply_log newer WHERE newer.id=l.id AND newer.revision>l.revision);

-- Preserve the itinerary and group behind an open or committed order.
-- Assignment, task, name and note edits remain independent.
CREATE TRIGGER IF NOT EXISTS kb_supply_itinerary BEFORE UPDATE OF payload ON kb_planning
 WHEN OLD.kind='departure' AND (
   json_extract(NEW.payload,'$.archived') IS NOT 0
   OR upper(json_extract(NEW.payload,'$.product.id')) IS NOT upper(json_extract(OLD.payload,'$.product.id'))
   OR CAST((json_extract(NEW.payload,'$.startDate')+978318000)/86400 AS INTEGER)
      IS NOT CAST((json_extract(OLD.payload,'$.startDate')+978318000)/86400 AS INTEGER)
   OR CAST((json_extract(NEW.payload,'$.endDate')+978318000)/86400 AS INTEGER)
      IS NOT CAST((json_extract(OLD.payload,'$.endDate')+978318000)/86400 AS INTEGER))
 AND EXISTS(SELECT 1 FROM kb_supply_order o WHERE o.agency=OLD.org AND o.departure=OLD.id
   AND o.status NOT IN ('cancelled','rejected','expired'))
 BEGIN SELECT RAISE(IGNORE); END;
CREATE TRIGGER IF NOT EXISTS kb_supply_preserve_group BEFORE UPDATE OF payload ON kb_departure_ops
 WHEN EXISTS(SELECT 1 FROM kb_supply_order o WHERE o.agency=OLD.org AND o.departure=OLD.departure
   AND o.status NOT IN ('cancelled','rejected','expired') AND NOT EXISTS(
    SELECT 1 FROM json_each(NEW.payload,'$.groups') g WHERE json_extract(g.value,'$.id')=o.group_id))
 BEGIN SELECT RAISE(IGNORE); END;
-- Legacy clients must also resolve pending supplier decisions before
-- departure and financial close. Time-expired requests do not block work.
CREATE TRIGGER IF NOT EXISTS kb_supply_open_decisions BEFORE INSERT ON kb_close_event
 WHEN NEW.action IN ('depart','close')
 AND EXISTS(SELECT 1 FROM kb_supply_order o WHERE o.agency=NEW.org AND o.departure=NEW.departure
   AND o.status IN ('held','requested','quoted','pending','cancelPending'))
 BEGIN SELECT RAISE(IGNORE); END;
