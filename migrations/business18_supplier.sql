-- Master 06. Each command appends one event at the next agreement revision.
-- Rates, issued signatures and delivery of a particular original never mutate.
CREATE TABLE IF NOT EXISTS kb_supplier_log(
 seq INTEGER PRIMARY KEY AUTOINCREMENT,
 agreement TEXT NOT NULL CHECK(length(agreement)=36),
 revision INTEGER NOT NULL CHECK(revision BETWEEN 1 AND 250),
 id TEXT NOT NULL CHECK(length(id)=36),
 agency TEXT NOT NULL REFERENCES kb_org(id),
 supplier TEXT NOT NULL REFERENCES kb_org(id),
 org TEXT NOT NULL REFERENCES kb_org(id), actor TEXT NOT NULL REFERENCES kb_people(uid),
 action TEXT NOT NULL CHECK(action IN ('invite','join','decline','withdraw','request','message','offer','import','accept','sign','end')),
 state TEXT NOT NULL CHECK(state IN ('invited','open','declined','withdrawn','requested','offered','accepted','active','ended')),
 version INTEGER NOT NULL CHECK(version BETWEEN 0 AND 30),
 active INTEGER NOT NULL CHECK(active BETWEEN 0 AND version),
 payload TEXT NOT NULL CHECK(json_valid(payload) AND length(payload)<=32768),
 fingerprint TEXT NOT NULL CHECK(length(fingerprint)=64),
 created INTEGER NOT NULL DEFAULT(unixepoch()),
 UNIQUE(agreement,revision), UNIQUE(agreement,id), UNIQUE(org,id),
 CHECK(agency<>supplier AND org IN (agency,supplier)),
 CHECK((action='invite')=(revision=1) AND (revision>1 OR (state='invited' AND version=0 AND agreement=id))),
 CHECK(action<>'import' OR org=agency), CHECK(action<>'request' OR org=agency),
 CHECK(action<>'sign' OR length(json_extract(payload,'$.signature')) IS 86)
);
CREATE INDEX IF NOT EXISTS kb_supplier_agency ON kb_supplier_log(agency,seq);
CREATE INDEX IF NOT EXISTS kb_supplier_supplier ON kb_supplier_log(supplier,seq);
CREATE INDEX IF NOT EXISTS kb_supplier_expiry ON kb_supplier_log(org,action,created);
CREATE INDEX IF NOT EXISTS kb_supplier_version ON kb_supplier_log(agreement,version,action);
CREATE INDEX IF NOT EXISTS kb_supplier_pdf ON kb_supplier_log(agency,json_extract(payload,'$.importID')) WHERE action='import';
CREATE UNIQUE INDEX IF NOT EXISTS kb_supplier_one_join ON kb_supplier_log(agreement) WHERE action='join';
CREATE UNIQUE INDEX IF NOT EXISTS kb_supplier_one_offer ON kb_supplier_log(agreement,version) WHERE action IN ('import','offer');
CREATE UNIQUE INDEX IF NOT EXISTS kb_supplier_one_accept ON kb_supplier_log(agreement,version) WHERE action='accept';
CREATE UNIQUE INDEX IF NOT EXISTS kb_supplier_one_signature ON kb_supplier_log(agreement,version,org) WHERE action='sign';
CREATE TRIGGER IF NOT EXISTS kb_supplier_no_edit BEFORE UPDATE ON kb_supplier_log
 BEGIN SELECT RAISE(ABORT,'SUPPLIER_EVENT_IMMUTABLE'); END;
CREATE TRIGGER IF NOT EXISTS kb_supplier_no_delete BEFORE DELETE ON kb_supplier_log
 BEGIN SELECT RAISE(ABORT,'SUPPLIER_EVENT_IMMUTABLE'); END;

CREATE VIEW IF NOT EXISTS kb_supplier_company AS
 SELECT o.id,o.name,o.slug,o.owner,v.verification='verified' AS verified,
   (o.legal<>'suspended' AND NOT EXISTS(SELECT 1 FROM kb_draft d WHERE d.org=o.id
     AND json_extract(d.payload,'$.ownerPending')=1)) AS enabled
 FROM kb_org o JOIN kb_native_org_status v ON v.id=o.id;
CREATE VIEW IF NOT EXISTS kb_supplier_actor AS
 SELECT a.hash,a.device,a.org,a.uid,a.role,c.name,c.slug,c.verified
 FROM kb_native_access a JOIN kb_supplier_company c ON a.org=c.id AND c.enabled=1
 WHERE (a.role='owner' AND a.uid=c.owner) OR a.role='admin';

-- Pin legal entities, representatives and public keys at the start. A change
-- of owner or registered name cannot silently transfer signature authority.
CREATE VIEW IF NOT EXISTS kb_supplier_head AS
 SELECT i.agreement,i.agency,i.supplier,i.org inviter,i.created+604800 expiry,
    i.payload invite,h.revision,h.seq,h.version,h.active,h.created changed,
    iif(h.state='invited' AND i.created+604800<=unixepoch(),'expired',h.state) state,
    a.verified agencyVerified,s.verified supplierVerified,
    (a.enabled AND s.enabled AND a.owner<>s.owner
     AND a.owner=json_extract(i.payload,'$.agency.owner') AND s.owner=json_extract(i.payload,'$.supplier.owner')
     AND a.name=json_extract(i.payload,'$.agency.name') AND s.name=json_extract(i.payload,'$.supplier.name')
     AND a.slug=json_extract(i.payload,'$.agency.slug') AND s.slug=json_extract(i.payload,'$.supplier.slug')) intact,
    json_extract(iif(i.org=i.agency,i.payload,j.payload),'$.publicKey') agencyKey,
    json_extract(iif(i.org=i.supplier,i.payload,j.payload),'$.publicKey') supplierKey
 FROM kb_supplier_log i JOIN kb_supplier_log h ON h.agreement=i.agreement AND
   h.revision=(SELECT max(r.revision) FROM kb_supplier_log r WHERE r.agreement=i.agreement)
 LEFT JOIN kb_supplier_log j ON j.agreement=i.agreement AND j.action='join'
 JOIN kb_supplier_company a ON a.id=i.agency JOIN kb_supplier_company s ON s.id=i.supplier
 WHERE i.revision=1;

-- An active price remains usable during renegotiation. A new edition takes
-- its place only when BOTH signatures for the same challenge are recorded.
CREATE VIEW IF NOT EXISTS kb_supplier_rates AS
 SELECT h.agency org,h.agreement id,h.active revision,
  json_extract(o.payload,'$.terms.number') number,h.agreement partnerID,
  json_extract(h.invite,'$.supplier.name') partnerName,1 partnerRevision,
  json_extract(h.invite,'$.component') component,h.supplier supplierOrg,
  json_extract(o.payload,'$.terms.kind') kind,json_extract(o.payload,'$.terms.unit') unit,
  json_extract(o.payload,'$.terms.startDay') startDay,json_extract(o.payload,'$.terms.endDay') endDay,
  json_extract(o.payload,'$.terms.currency') currency,json_extract(o.payload,'$.terms.tariffMinor') tariffMinor,
  json_extract(o.payload,'$.terms.releaseDays') releaseDays,json_extract(o.payload,'$.terms.paymentDays') paymentDays,
  json_extract(o.payload,'$.terms.quota') quota,json_extract(c.payload,'$.digest') editionDigest,
  (SELECT json_extract(b.payload,'$.importID') FROM kb_supplier_log b WHERE b.agreement=h.agreement
    AND b.version<=h.active AND b.action='import' ORDER BY b.version DESC LIMIT 1) importID
 FROM kb_supplier_head h
 JOIN kb_supplier_log o ON o.agreement=h.agreement AND o.version=h.active AND o.action IN ('offer','import')
 JOIN kb_supplier_log c ON c.agreement=h.agreement AND c.version=h.active AND c.action='accept'
 WHERE h.state<>'ended' AND h.active>0 AND h.intact=1 AND h.agencyVerified=1 AND h.supplierVerified=1
 AND (SELECT count(DISTINCT x.org) FROM kb_supplier_log x WHERE x.agreement=h.agreement
        AND x.version=h.active AND x.action='sign' AND x.org IN (h.agency,h.supplier)
        AND json_extract(x.payload,'$.digest')=json_extract(c.payload,'$.digest'))=2;

-- Keep private paperwork usable until the supplier also signs. Thereafter
-- only the bilateral edition is offered for new work. Stored task snapshots
-- never consult either directory to display their original amount.
CREATE VIEW IF NOT EXISTS kb_departure_rate AS
 SELECT c.org,c.id,c.revision,c.number,p.id AS partnerID,p.name AS partnerName,
        p.revision AS partnerRevision,p.kind AS component,c.kind,c.unit,
        c.start_day AS startDay,c.end_day AS endDay,c.currency,
        c.tariff_minor AS tariffMinor,c.release_days AS releaseDays,
        c.payment_days AS paymentDays,c.quota,
        NULL AS editionDigest,NULL AS supplierOrg,NULL AS importID
 FROM kb_partner_contract c JOIN kb_partner p ON p.org=c.org AND p.id=c.partner
 WHERE c.archived=0 AND p.archived=0
   -- Ending or suspending an agreement must not resurrect the earlier
   -- private copy. The signed terms may already have been superseded.
   AND NOT EXISTS (
     SELECT 1 FROM kb_supplier_log i
     WHERE i.agency=c.org AND i.action='import' AND json_extract(i.payload,'$.importID')=c.id
       AND EXISTS (SELECT 1 FROM kb_supplier_log a WHERE a.agreement=i.agreement
                   AND a.action='sign' AND a.active>=i.version AND a.active>0)
   )
 UNION ALL
 SELECT r.org,r.id,r.revision,r.number,r.partnerID,r.partnerName,r.partnerRevision,
        r.component,r.kind,r.unit,r.startDay,r.endDay,r.currency,r.tariffMinor,
        r.releaseDays,r.paymentDays,r.quota,r.editionDigest,r.supplierOrg,r.importID
 FROM kb_supplier_rates r
 WHERE r.supplierOrg<>r.org AND length(r.editionDigest)=64 AND r.editionDigest NOT GLOB '*[^0-9a-f]*'
   AND NOT EXISTS(SELECT 1 FROM kb_partner_contract c WHERE c.org=r.org AND c.id=r.id AND c.id IS NOT r.importID);
