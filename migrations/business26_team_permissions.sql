-- A responsibility belongs to exactly one membership revision. The wire format
-- is an array of names. The private mask uses 1=admin, 2=sales, 4=booking,
-- 8=cashier and 16=guide. No bit can create ownership or platform privileges.
CREATE TABLE IF NOT EXISTS kb_team_assignment (
 org TEXT NOT NULL REFERENCES kb_org(id), invitation_id TEXT NOT NULL,
 version INTEGER NOT NULL CHECK(version>1),
 mask INTEGER NOT NULL CHECK(typeof(mask)='integer' AND mask BETWEEN 0 AND 31),
 explicit_duties INTEGER NOT NULL CHECK(explicit_duties IN (0,1)),
 issuer TEXT NOT NULL REFERENCES kb_people(uid),
 PRIMARY KEY(org,invitation_id,version),
 CHECK((explicit_duties=1 AND mask>0) OR (explicit_duties=0 AND mask IN (0,6,7,8,16)))
);
CREATE INDEX IF NOT EXISTS kb_team_by_issuer ON kb_team_assignment(org,issuer);

-- A pending invitation reserves revision 2. Accepted assignments advance once,
-- including when the legacy role remains operator. Older grants and task tokens
-- cannot follow a role change. No grant exists while the offer is pending.
CREATE TRIGGER IF NOT EXISTS kb_team_install_assignment AFTER INSERT ON kb_team_assignment
 BEGIN
  SELECT RAISE(ABORT,'INVALID_ASSIGNMENT') WHERE NOT EXISTS(
   SELECT 1 FROM kb_invitation i JOIN kb_team_access a ON a.org=i.org AND a.uid=NEW.issuer
   WHERE i.org=NEW.org AND i.id=NEW.invitation_id AND i.version=NEW.version-1
    AND i.revoked IS NULL AND i.recipient<>'owner:'||i.org AND a.pending=0
    AND i.member IS NOT NEW.issuer AND (a.role='owner' OR
     (a.role='admin' AND i.role<>'admin' AND (NEW.mask & 1)=0))
    AND (i.member IS NOT NULL OR i.role=CASE WHEN (NEW.mask & 1)<>0 THEN 'admin'
       WHEN (NEW.mask & 6)<>0 THEN 'operator' ELSE 'viewer' END));
  -- Existing departure membership reads viewer guides from kb_team_duty.
  -- Its trigger advances an accepted viewer to the target version itself.
  INSERT INTO kb_team_duty(org,invitation_id,version,duty,issuer)
   SELECT NEW.org,NEW.invitation_id,NEW.version,'guide',NEW.issuer
   WHERE (NEW.mask & 23)=16;
  UPDATE kb_invitation SET version=NEW.version,
   role=CASE WHEN (NEW.mask & 1)<>0 THEN 'admin' WHEN (NEW.mask & 6)<>0 THEN 'operator' ELSE 'viewer' END
   WHERE org=NEW.org AND id=NEW.invitation_id AND version=NEW.version-1
    AND member IS NOT NULL AND revoked IS NULL;
 END;

-- Cashier status remains authoritative in the finance journal. A later revoke
-- overrides the assignment until the owner explicitly grants it again.
CREATE TRIGGER IF NOT EXISTS kb_team_grant_assignment AFTER UPDATE OF member,version ON kb_invitation
 WHEN NEW.member IS NOT NULL AND NEW.revoked IS NULL AND NEW.version=OLD.version+1
 BEGIN
  INSERT INTO kb_fin_event(org,id,actor,kind,amount,target,note,witness,fingerprint)
   SELECT NEW.org,lower(hex(randomblob(4))||'-'||hex(randomblob(2))||'-4'||substr(hex(randomblob(2)),2)||'-8'||substr(hex(randomblob(2)),2)||'-'||hex(randomblob(6))),
    d.issuer,'grant',0,NEW.member,'Назначение кассира',NEW.id||':'||NEW.version,lower(hex(randomblob(32)))
   FROM kb_team_assignment d WHERE d.org=NEW.org AND d.invitation_id=NEW.id
    AND d.version=NEW.version AND (d.mask & 8)<>0;
 END;

-- An administrator cannot leave behind unclaimed codes after demotion/removal.
CREATE TRIGGER IF NOT EXISTS kb_team_retire_offers AFTER UPDATE OF role,revoked ON kb_invitation
 WHEN OLD.member IS NOT NULL AND OLD.role='admin' AND OLD.revoked IS NULL
  AND (NEW.role<>'admin' OR NEW.revoked IS NOT NULL)
 BEGIN
  UPDATE kb_invitation SET revoked=unixepoch(),version=version+1
   WHERE org=OLD.org AND member IS NULL AND revoked IS NULL AND id IN
    (SELECT invitation_id FROM kb_team_assignment WHERE org=OLD.org AND issuer=OLD.member);
 END;

-- Historical operator and admin memberships preserve their old duties. The
-- bootstrap custodian remains an operator pending the separate owner handoff.
CREATE VIEW IF NOT EXISTS kb_team_permissions AS
 SELECT t.org,t.uid,t.role,t.cashier,
   CASE WHEN d.mask IS NULL THEN t.guide ELSE (d.mask & 16)<>0 END AS guide,
   t.witness,t.version,t.invitation_id,t.pending,
   t.role IN ('owner','admin') AS admin,
   CASE WHEN d.mask IS NULL THEN t.role IN ('owner','admin','operator') ELSE (d.mask & 2)<>0 END AS sales,
   CASE WHEN d.mask IS NULL THEN t.role IN ('owner','admin','operator') ELSE (d.mask & 4)<>0 END AS booking,
   coalesce(d.explicit_duties,0) AS explicit_duties
 FROM kb_team_access t LEFT JOIN kb_team_assignment d
 ON d.org=t.org AND d.invitation_id=t.invitation_id AND d.version=t.version;

CREATE VIEW IF NOT EXISTS kb_team_offers AS
 SELECT i.*,
   CASE WHEN i.recipient='owner:'||i.org THEN 0
    ELSE (coalesce(d.mask,CASE WHEN i.role='admin' THEN 7 WHEN i.role='operator' THEN 6
       WHEN i.assignedRole='guide' THEN 16 WHEN i.assignedRole='cashier' THEN 8 ELSE 0 END)
     & CASE WHEN i.member IS NULL THEN 31 ELSE 23 END) | (8*i.cashierAssigned)
    END AS dutyMask
 FROM kb_team_invitation i LEFT JOIN kb_team_assignment d
 ON d.org=i.org AND d.invitation_id=i.id AND d.version=i.version+(i.member IS NULL);

-- Financial authorization uses the current duties, never the storage role
-- alone. Organization administration and booking do not imply sales. Keep
-- everyone in the member list so the owner can grant or recover custody.
CREATE VIEW IF NOT EXISTS kb_fin_permitted_members AS
 SELECT org,uid,CASE WHEN sales=1 THEN role ELSE 'viewer' END AS role,cashier,witness
 FROM kb_team_permissions;

CREATE VIEW IF NOT EXISTS kb_fin_permitted AS
 SELECT a.hash,a.device,a.uid,a.org,m.role,m.cashier,coalesce(v.revision,0) revision,
  coalesce((SELECT target FROM kb_fin_event e WHERE e.org=a.org AND e.kind='policy' ORDER BY seq DESC LIMIT 1),'owner') mode
 FROM kb_native_access a JOIN kb_fin_permitted_members m ON a.uid=m.uid AND a.org=m.org
 LEFT JOIN kb_fin_clock v ON v.org=a.org
 WHERE m.role IN ('owner','admin','operator') OR m.cashier=1;

-- Cashiers need a still-active grant and a pending request. Only the
-- originating cashier may keep reading the receipt after the request clears.
CREATE VIEW IF NOT EXISTS kb_collection_permitted AS
 SELECT a.hash,a.device,a.uid,a.role,a.role='owner' AS owner,s.*,
 c.data,s.phase<>'closed' AND s.legacy=0 AND c.id IS NULL
   AND s.paid>=0 AND s.paid<s.total AND (s.request_id IS NULL OR s.requested=s.total-s.paid) AS canCreate,
 s.phase<>'closed' AND s.legacy=0 AND c.id IS NOT NULL
   AND (a.role='owner' OR (a.role IN ('admin','operator') AND a.uid=s.actor)
     OR s.request_id IS NOT NULL) AS canRefresh
 FROM kb_fin_permitted a JOIN kb_collection_sale s ON s.org=a.org
 LEFT JOIN kb_collection_current c ON c.org=s.org AND c.sale=s.id
 WHERE a.role='owner' OR (a.role IN ('admin','operator') AND a.uid=s.actor)
 OR (a.cashier=1 AND a.mode IN ('cashier','hybrid') AND
    (s.request_id IS NOT NULL OR EXISTS(SELECT 1 FROM kb_collection_log x
       WHERE x.org=s.org AND x.sale=s.id AND x.revision=1 AND x.actor=a.uid)));

-- Check capabilities in the statements that read or change data. An old
-- device, an outdated tab or a client-supplied role cannot bypass revocation.
CREATE VIEW IF NOT EXISTS kb_staff_sales AS
 SELECT a.* FROM kb_native_access a JOIN kb_team_permissions p
 ON p.org=a.org AND p.uid=a.uid WHERE p.sales=1;
CREATE VIEW IF NOT EXISTS kb_staff_planning AS
 SELECT a.*,p.booking FROM kb_native_access a JOIN kb_team_permissions p
 ON p.org=a.org AND p.uid=a.uid WHERE p.sales=1 OR p.booking=1;

-- Keep the existing task token: it covers the invitation revision, role
-- and cashier grant. A changed responsibility invalidates old assignments.
CREATE VIEW IF NOT EXISTS kb_staff_member AS
 SELECT m.org,m.uid,m.role,m.version,m.cashier,p.guide,
  CASE WHEN p.explicit_duties=1 THEN p.booking ELSE m.manager END AS manager,
  m.token,p.sales,p.booking,p.explicit_duties,
  CASE WHEN p.explicit_duties=1 THEN p.admin+2*p.sales+4*p.booking+8*m.cashier+16*p.guide END AS dutyMask
 FROM kb_departure_member m JOIN kb_team_permissions p ON p.org=m.org AND p.uid=m.uid
 WHERE p.explicit_duties=0 OR (p.sales OR p.booking OR p.cashier OR p.guide);
CREATE VIEW IF NOT EXISTS kb_staff_departure AS
 SELECT a.hash,a.device,m.* FROM kb_native_access a
 JOIN kb_staff_member m ON m.org=a.org AND m.uid=a.uid;

CREATE VIEW IF NOT EXISTS kb_staff_partner AS
 SELECT a.hash,a.device,a.org,a.uid FROM kb_staff_departure a WHERE a.manager=1;
CREATE VIEW IF NOT EXISTS kb_staff_supplier AS
 SELECT a.hash,a.device,a.org,a.uid,a.role,c.name,c.slug,c.verified
 FROM kb_staff_departure a JOIN kb_supplier_company c ON a.org=c.id AND c.enabled=1
 WHERE a.manager=1 AND (a.role<>'owner' OR a.uid=c.owner);
