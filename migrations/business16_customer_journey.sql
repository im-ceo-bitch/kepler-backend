-- Master 04. The departure plan and reserved sale remain authoritative.
-- No duplicate traveler profile, passport scans, billing or supplier data.
CREATE TABLE IF NOT EXISTS kb_journey_clock(
 org TEXT NOT NULL, departure TEXT NOT NULL, revision INTEGER NOT NULL CHECK(revision>0),
 PRIMARY KEY(org,departure)
);
CREATE TABLE IF NOT EXISTS kb_journey_group(
 org TEXT NOT NULL, departure TEXT NOT NULL, group_id TEXT NOT NULL,
 details TEXT NOT NULL CHECK(substr(details,1,3)='v1:'), guide_binding TEXT,
 editor TEXT NOT NULL REFERENCES kb_people(uid), changed INTEGER NOT NULL DEFAULT (unixepoch()),
 PRIMARY KEY(org,departure,group_id),
 FOREIGN KEY(org,departure) REFERENCES kb_departure_ops(org,departure)
);
CREATE TABLE IF NOT EXISTS kb_journey_person(
 org TEXT NOT NULL, departure TEXT NOT NULL, sale TEXT NOT NULL, slot INTEGER NOT NULL,
 group_id TEXT, lodging TEXT NOT NULL CHECK(substr(lodging,1,3)='v1:'),
 share INTEGER NOT NULL CHECK(share IN (0,1)),
 attendance TEXT NOT NULL DEFAULT 'unknown' CHECK(attendance IN ('unknown','present','absent')),
 issue TEXT CHECK(substr(issue,1,3)='v1:'), reporter TEXT REFERENCES kb_people(uid),
 editor TEXT NOT NULL REFERENCES kb_people(uid), changed INTEGER NOT NULL DEFAULT (unixepoch()),
 PRIMARY KEY(org,sale,slot),
 FOREIGN KEY(org,departure) REFERENCES kb_departure_ops(org,departure),
 FOREIGN KEY(org,sale,slot) REFERENCES kb_active_traveler(org,sale,slot),
 CHECK(group_id IS NOT NULL OR (attendance='unknown' AND share=0 AND issue IS NULL))
);
CREATE INDEX IF NOT EXISTS kb_journey_occupancy ON kb_journey_person(org,departure,group_id);

-- One current document of each kind per traveler. A revocation destroys
-- the ciphertext. No old URL can resolve to a replacement for the same kind.
CREATE TABLE IF NOT EXISTS kb_journey_document(
 org TEXT NOT NULL, departure TEXT NOT NULL, sale TEXT NOT NULL, slot INTEGER NOT NULL,
 kind TEXT NOT NULL CHECK(kind IN ('ticket','voucher','visa')),
 version INTEGER NOT NULL CHECK(version>0), pages INTEGER NOT NULL CHECK(pages BETWEEN 1 AND 4),
 issued_at INTEGER NOT NULL DEFAULT (unixepoch()), cipher TEXT NOT NULL
   CHECK(length(cipher) BETWEEN 64 AND 1700000 AND substr(cipher,1,3)='v2:'),
 editor TEXT NOT NULL REFERENCES kb_people(uid),
 PRIMARY KEY(org,sale,slot,kind),
 FOREIGN KEY(org,departure) REFERENCES kb_departure_ops(org,departure),
 FOREIGN KEY(org,sale,slot) REFERENCES kb_active_traveler(org,sale,slot)
);
CREATE TABLE IF NOT EXISTS kb_journey_document_log(
 org TEXT NOT NULL, departure TEXT NOT NULL, sale TEXT NOT NULL, slot INTEGER NOT NULL,
 kind TEXT NOT NULL, version INTEGER NOT NULL, action TEXT NOT NULL CHECK(action IN ('issue','revoke')),
 actor TEXT NOT NULL REFERENCES kb_people(uid), recorded INTEGER NOT NULL DEFAULT (unixepoch()),
 PRIMARY KEY(org,sale,slot,kind,version,action)
);
CREATE TRIGGER IF NOT EXISTS kb_journey_document_audit AFTER INSERT ON kb_journey_document
 BEGIN
   INSERT INTO kb_journey_document_log(org,departure,sale,slot,kind,version,action,actor)
    VALUES (NEW.org,NEW.departure,NEW.sale,NEW.slot,NEW.kind,NEW.version,'issue',NEW.editor);
 END;
CREATE TRIGGER IF NOT EXISTS kb_journey_revoke AFTER INSERT ON kb_journey_document_log
 WHEN NEW.action='revoke'
 BEGIN
  DELETE FROM kb_journey_document WHERE org=NEW.org AND sale=NEW.sale AND slot=NEW.slot
   AND kind=NEW.kind AND departure=NEW.departure AND version=NEW.version;
 END;
CREATE VIEW IF NOT EXISTS kb_journey_current AS
 SELECT b.org,b.departure,coalesce(c.revision,0) AS revision
 FROM kb_departure_ops b JOIN kb_planning p
 ON p.org=b.org AND p.kind='departure' AND p.id=b.departure AND p.revision=b.plan_revision
 LEFT JOIN kb_journey_clock c ON c.org=b.org AND c.departure=b.departure
 WHERE json_extract(p.payload,'$.archived')=0;
CREATE VIEW IF NOT EXISTS kb_journey_groups AS
 SELECT b.org,b.departure,json_extract(j.value,'$.id') AS group_id,json_extract(j.value,'$.name') AS name,
   json_extract(j.value,'$.seats') AS seats, j.key AS position,
   (SELECT count(*) FROM kb_journey_person x WHERE x.org=b.org AND x.departure=b.departure
     AND x.group_id=json_extract(j.value,'$.id')) AS assigned
 FROM kb_departure_ops b,json_each(b.payload,'$.groups') j;
-- Assignment follows the exact current employment witness. A generic
-- departure task without a group never authorizes the passenger roster.
CREATE VIEW IF NOT EXISTS kb_journey_guides AS
 SELECT b.org,b.departure,json_extract(j.value,'$.groupID') AS group_id,m.uid,
  m.uid||'#'||m.token AS binding
 FROM kb_departure_ops b,json_each(b.payload,'$.tasks') j
 JOIN kb_departure_member m ON m.org=b.org AND m.uid=json_extract(j.value,'$.assigneeID')
 AND m.token=json_extract(j.value,'$.memberToken')
 WHERE json_extract(j.value,'$.component')='guide' AND json_extract(j.value,'$.groupID') IS NOT NULL
 AND (m.manager=1 OR m.guide=1 OR m.role='operator');
CREATE VIEW IF NOT EXISTS kb_journey_schedule AS
 SELECT g.*,x.details,x.guide_binding,
   (SELECT j.binding FROM kb_journey_guides j WHERE j.org=g.org AND j.departure=g.departure
    AND j.group_id=g.group_id ORDER BY j.binding LIMIT 1) AS binding
 FROM kb_journey_groups g LEFT JOIN kb_journey_group x
 ON x.org=g.org AND x.departure=g.departure AND x.group_id=g.group_id;
CREATE VIEW IF NOT EXISTS kb_journey_roster AS
 SELECT s.org,s.group_id AS departure,s.id,s.actor,t.slot,t.data,s.contact,
  EXISTS(SELECT 1 FROM kb_scan_event e WHERE e.org=t.org AND e.sale=t.sale AND e.slot=t.slot
    AND e.revision=t.revision AND e.kind='verified') AS verified,
  x.group_id,x.lodging,coalesce(x.share,0) AS share,coalesce(x.attendance,'unknown') AS attendance,x.issue,
  (SELECT json_group_array(json_object('kind',z.kind,'version',z.version,'pages',z.pages,'issuedAt',z.issued_at))
   FROM kb_journey_document z WHERE z.org=t.org AND z.sale=t.sale AND z.slot=t.slot
      AND z.departure=s.group_id) AS documents
 FROM kb_active_sale s JOIN kb_active_traveler t ON t.org=s.org AND t.sale=s.id
 LEFT JOIN kb_journey_person x ON x.org=t.org AND x.sale=t.sale AND x.slot=t.slot AND x.departure=s.group_id
 WHERE s.state='reserved';
-- Existing Master 02 handler treats a no-row RETURNING as a conflict.
-- Occupied groups cannot be removed, renamed by id or overbooked by editing seats.
CREATE TRIGGER IF NOT EXISTS kb_journey_group_fence BEFORE UPDATE OF payload ON kb_departure_ops
 WHEN EXISTS(SELECT 1 FROM kb_journey_person x WHERE x.org=OLD.org AND x.departure=OLD.departure
 AND x.group_id IS NOT NULL GROUP BY x.group_id
 HAVING count(*)>coalesce((SELECT json_extract(j.value,'$.seats') FROM json_each(NEW.payload,'$.groups') j
  WHERE json_extract(j.value,'$.id')=x.group_id),0))
 BEGIN SELECT RAISE(IGNORE); END;
CREATE TRIGGER IF NOT EXISTS kb_journey_plan_change AFTER UPDATE OF payload ON kb_departure_ops
 BEGIN
  DELETE FROM kb_journey_group WHERE org=NEW.org AND departure=NEW.departure AND NOT EXISTS(
    SELECT 1 FROM json_each(NEW.payload,'$.groups') g WHERE json_extract(g.value,'$.id')=kb_journey_group.group_id);
  UPDATE kb_journey_group SET guide_binding=NULL WHERE org=NEW.org AND departure=NEW.departure
   AND guide_binding IS NOT NULL AND NOT EXISTS(
    SELECT 1 FROM json_each(NEW.payload,'$.tasks') t WHERE json_extract(t.value,'$.component')='guide'
    AND json_extract(t.value,'$.groupID')=kb_journey_group.group_id
    AND json_extract(t.value,'$.assigneeID')||'#'||json_extract(t.value,'$.memberToken')=kb_journey_group.guide_binding);
  INSERT INTO kb_journey_clock VALUES(NEW.org,NEW.departure,1)
    ON CONFLICT(org,departure) DO UPDATE SET revision=revision+1;
 END;
CREATE TRIGGER IF NOT EXISTS kb_journey_membership AFTER UPDATE OF member,version,revoked ON kb_invitation
 WHEN OLD.member IS NOT NULL
 BEGIN
  UPDATE kb_journey_clock SET revision=revision+1 WHERE org=OLD.org AND departure IN
   (SELECT departure FROM kb_departure_index WHERE org=OLD.org AND uid=OLD.member);
 END;
CREATE TRIGGER IF NOT EXISTS kb_journey_sale_change AFTER UPDATE OF state ON kb_active_sale
 WHEN NEW.state<>OLD.state AND (OLD.state='reserved' OR NEW.state='reserved')
 BEGIN
  DELETE FROM kb_journey_person WHERE org=NEW.org AND sale=NEW.id AND NEW.state<>'reserved';
  DELETE FROM kb_journey_document WHERE org=NEW.org AND sale=NEW.id AND NEW.state<>'reserved';
  INSERT INTO kb_journey_clock VALUES(NEW.org,NEW.group_id,1)
   ON CONFLICT(org,departure) DO UPDATE SET revision=revision+1;
 END;
CREATE TRIGGER IF NOT EXISTS kb_journey_tick_group_insert AFTER INSERT ON kb_journey_group
 BEGIN
  INSERT INTO kb_journey_clock VALUES(NEW.org,NEW.departure,1)
   ON CONFLICT(org,departure) DO UPDATE SET revision=revision+1;
 END;
CREATE TRIGGER IF NOT EXISTS kb_journey_tick_group_update AFTER UPDATE ON kb_journey_group
 BEGIN
  INSERT INTO kb_journey_clock VALUES(NEW.org,NEW.departure,1)
   ON CONFLICT(org,departure) DO UPDATE SET revision=revision+1;
 END;
CREATE TRIGGER IF NOT EXISTS kb_journey_tick_person_insert AFTER INSERT ON kb_journey_person
 BEGIN
  INSERT INTO kb_journey_clock VALUES(NEW.org,NEW.departure,1)
   ON CONFLICT(org,departure) DO UPDATE SET revision=revision+1;
 END;
CREATE TRIGGER IF NOT EXISTS kb_journey_tick_person_update AFTER UPDATE ON kb_journey_person
 BEGIN
  INSERT INTO kb_journey_clock VALUES(NEW.org,NEW.departure,1)
   ON CONFLICT(org,departure) DO UPDATE SET revision=revision+1;
 END;
CREATE TRIGGER IF NOT EXISTS kb_journey_tick_document_log_insert AFTER INSERT ON kb_journey_document_log
 BEGIN
  INSERT INTO kb_journey_clock VALUES(NEW.org,NEW.departure,1)
   ON CONFLICT(org,departure) DO UPDATE SET revision=revision+1;
 END;
-- A cashier grant/revocation changes the task witness even when the invitation
-- itself stays unchanged. Retire cached guide contacts in affected trips.
CREATE TRIGGER IF NOT EXISTS kb_journey_duty AFTER INSERT ON kb_fin_event
 WHEN NEW.kind IN ('grant','revoke')
 BEGIN
  UPDATE kb_journey_clock SET revision=revision+1 WHERE org=NEW.org AND departure IN
    (SELECT departure FROM kb_departure_index WHERE org=NEW.org AND uid=NEW.target);
 END;
CREATE TRIGGER IF NOT EXISTS kb_journey_owner AFTER UPDATE OF owner ON kb_org
 WHEN NEW.owner<>OLD.owner
 BEGIN
  UPDATE kb_journey_clock SET revision=revision+1 WHERE org=NEW.id;
 END;

-- One proof is bound to an immutable invitation and a single traveler revision.
-- Neither QR contents, names, passport numbers, bearer tokens nor codes are persisted here.
CREATE TABLE IF NOT EXISTS kb_trip_proof(
 challenge TEXT PRIMARY KEY NOT NULL CHECK(length(challenge)=64),
 org TEXT NOT NULL, sale TEXT NOT NULL, invite TEXT NOT NULL,
 created INTEGER NOT NULL DEFAULT(unixepoch()), slot INTEGER, traveler_version INTEGER,
 verifier TEXT, failures INTEGER NOT NULL DEFAULT 0 CHECK(failures BETWEEN 0 AND 5),
 access_hash TEXT UNIQUE, access_until INTEGER,
 FOREIGN KEY(org,sale,invite) REFERENCES kb_connect_invite(org,sale,id) ON DELETE CASCADE,
 CHECK((access_hash IS NULL AND access_until IS NULL) OR
       (slot IS NOT NULL AND verifier IS NULL AND length(access_hash)=64 AND access_until IS NOT NULL))
);
CREATE INDEX IF NOT EXISTS kb_trip_attempts ON kb_trip_proof(org,sale,invite,created);
CREATE INDEX IF NOT EXISTS kb_trip_cleanup ON kb_trip_proof(created);
CREATE VIEW IF NOT EXISTS kb_trip_open AS
 SELECT i.org,i.sale,i.id AS invite,i.token_hash,i.expires,s.actor,s.title,s.category,s.start_day,s.party,b.total,b.paid
 FROM kb_connect_invite i JOIN kb_active_sale s ON s.org=i.org AND s.id=i.sale AND s.actor=i.actor
 JOIN kb_sale_portal_state b ON b.org=s.org AND b.sale=s.id AND b.actor=s.actor
 WHERE i.claimed IS NULL AND i.revoked IS NULL AND i.expires>unixepoch() AND s.state='reserved'
   AND b.ready=1 AND b.reconciled=1 AND b.paid BETWEEN 0 AND b.total;
CREATE VIEW IF NOT EXISTS kb_trip_verified AS
 SELECT p.*,v.token_hash,v.expires,v.title,v.category,v.start_day,v.party,v.total,v.paid
 FROM kb_trip_proof p JOIN kb_trip_open v USING(org,sale,invite)
 JOIN kb_active_traveler t ON t.org=p.org AND t.sale=p.sale AND t.slot=p.slot AND t.revision=p.traveler_version
 WHERE p.access_hash IS NOT NULL AND p.access_until>unixepoch();
CREATE TRIGGER IF NOT EXISTS kb_trip_withdraw AFTER UPDATE OF revoked,claimed ON kb_connect_invite
 WHEN NEW.revoked IS NOT NULL OR NEW.claimed IS NOT NULL
 BEGIN DELETE FROM kb_trip_proof WHERE org=NEW.org AND sale=NEW.sale AND invite=NEW.id; END;
CREATE TRIGGER IF NOT EXISTS kb_trip_invalidate_contact AFTER UPDATE OF contact ON kb_active_sale
 WHEN NEW.contact IS NOT OLD.contact
 BEGIN DELETE FROM kb_trip_proof WHERE org=NEW.org AND sale=NEW.id; END;

-- Master 04. Invitation status remains in kb_connect_delivery. This index of work
-- is populated atomically only for new notifications. No retroactive mass send.
CREATE TABLE IF NOT EXISTS kb_connect_job(
 attempt TEXT PRIMARY KEY NOT NULL, org TEXT NOT NULL, sale TEXT NOT NULL, invite TEXT NOT NULL,
 channel TEXT NOT NULL CHECK(channel IN ('sms','email')),
 topic TEXT NOT NULL CHECK(topic IN ('invite','document')),
 witness TEXT NOT NULL,
 state TEXT NOT NULL CHECK(state IN ('pending','blocked','sending','accepted','delivered','failed','unknown','withdrawn')),
 provider_id TEXT, changed INTEGER NOT NULL DEFAULT(unixepoch()),
 due INTEGER NOT NULL DEFAULT(unixepoch()), probes INTEGER NOT NULL DEFAULT 0 CHECK(probes BETWEEN 0 AND 12),
 FOREIGN KEY(org,sale,invite,channel) REFERENCES kb_connect_delivery(org,sale,invite,channel)
);
CREATE INDEX IF NOT EXISTS kb_connect_job_due ON kb_connect_job(org,state,due);
CREATE INDEX IF NOT EXISTS kb_connect_job_history ON kb_connect_job(org,sale,invite,topic,channel,changed);
CREATE UNIQUE INDEX IF NOT EXISTS kb_connect_doc_batch ON kb_connect_job(org,sale,invite,channel)
 WHERE topic='document' AND state IN ('pending','blocked');
CREATE TRIGGER IF NOT EXISTS kb_connect_job_new AFTER INSERT ON kb_connect_delivery
 WHEN NEW.channel IN ('sms','email') AND NEW.state='pending'
 BEGIN
  INSERT INTO kb_connect_job(attempt,org,sale,invite,channel,topic,witness,state)
  SELECT NEW.attempt,NEW.org,NEW.sale,NEW.invite,NEW.channel,'invite',coalesce(m.witness,'owner'),NEW.state
   FROM kb_connect_invite i JOIN kb_fin_member_access m ON m.org=i.org AND m.uid=i.actor
   WHERE i.org=NEW.org AND i.sale=NEW.sale AND i.id=NEW.invite AND i.revoked IS NULL AND i.claimed IS NULL
    AND m.role IN ('owner','admin','operator') LIMIT 1;
 END;
CREATE TRIGGER IF NOT EXISTS kb_connect_job_sync AFTER UPDATE OF state ON kb_connect_delivery
 WHEN NEW.channel IN ('sms','email')
 BEGIN
  UPDATE kb_connect_job SET state=NEW.state,provider_id=NEW.provider_id,changed=NEW.changed,
   due=NEW.changed+iif(NEW.state='blocked',300,60)
   WHERE attempt=NEW.attempt AND org=NEW.org AND sale=NEW.sale AND invite=NEW.invite
    AND channel=NEW.channel AND topic='invite' AND state<>'withdrawn';
 END;
-- Delivery of document notices is coalesced per reservation. Each notice has
-- exact witnesses, so removing the last referenced upload suppresses the notice.
CREATE TABLE IF NOT EXISTS kb_connect_doc_ref(
 attempt TEXT NOT NULL REFERENCES kb_connect_job(attempt),
 org TEXT NOT NULL, sale TEXT NOT NULL, slot INTEGER NOT NULL, kind TEXT NOT NULL, version INTEGER NOT NULL,
 PRIMARY KEY(org,sale,slot,kind,version,attempt)
);
CREATE INDEX IF NOT EXISTS kb_connect_doc_job ON kb_connect_doc_ref(attempt);
CREATE TRIGGER IF NOT EXISTS kb_connect_doc_new AFTER INSERT ON kb_journey_document
 BEGIN
  INSERT INTO kb_connect_job(attempt,org,sale,invite,channel,topic,witness,state,due)
  SELECT lower(hex(randomblob(4))||'-'||hex(randomblob(2))||'-4'||substr(hex(randomblob(2)),2)
   ||'-'||substr('89ab',1+(random() & 3),1)||substr(hex(randomblob(2)),2)||'-'||hex(randomblob(6))),
   j.org,j.sale,j.invite,j.channel,'document',j.witness,'pending',unixepoch()+30
   FROM kb_connect_job j JOIN kb_connect_invite i ON i.org=j.org AND i.sale=j.sale AND i.id=j.invite
   WHERE j.org=NEW.org AND j.sale=NEW.sale AND j.topic='invite' AND j.state IN ('accepted','delivered')
    AND i.revoked IS NULL AND i.claimed IS NULL AND i.expires>unixepoch()+30
   ON CONFLICT DO NOTHING;
  INSERT INTO kb_connect_doc_ref(attempt,org,sale,slot,kind,version)
   SELECT j.attempt,NEW.org,NEW.sale,NEW.slot,NEW.kind,NEW.version FROM kb_connect_job j
    WHERE j.org=NEW.org AND j.sale=NEW.sale AND j.topic='document' AND j.state IN ('pending','blocked')
   ON CONFLICT DO NOTHING;
 END;
CREATE TRIGGER IF NOT EXISTS kb_connect_doc_remove AFTER DELETE ON kb_journey_document
 BEGIN
  DELETE FROM kb_connect_doc_ref WHERE org=OLD.org AND sale=OLD.sale AND slot=OLD.slot AND kind=OLD.kind AND version=OLD.version;
  UPDATE kb_connect_job SET state='withdrawn',changed=unixepoch()
   WHERE org=OLD.org AND sale=OLD.sale AND topic='document' AND state IN ('pending','blocked')
    AND NOT EXISTS(SELECT 1 FROM kb_connect_doc_ref r WHERE r.attempt=kb_connect_job.attempt);
 END;
CREATE TRIGGER IF NOT EXISTS kb_connect_job_revoke AFTER UPDATE OF revoked,claimed ON kb_connect_invite
 WHEN NEW.revoked IS NOT NULL OR NEW.claimed IS NOT NULL
 BEGIN
  UPDATE kb_connect_job SET state='withdrawn',changed=unixepoch()
   WHERE org=NEW.org AND sale=NEW.sale AND invite=NEW.id AND state IN ('pending','blocked');
 END;
-- A device session is deliberately not required. The exact employee grant
-- authorizing the job, the invitation and the payment gate must all remain live.
CREATE VIEW IF NOT EXISTS kb_connect_live_job AS
 SELECT j.*,s.actor,s.id,s.contact,s.title,s.start_day,s.party,s.unit_minor,s.revision,
  b.paid AS cash_paid,b.total-b.paid AS cash_due,i.token_hash,i.token_cipher
 FROM kb_connect_job j JOIN kb_connect_invite i ON i.org=j.org AND i.sale=j.sale AND i.id=j.invite
 JOIN kb_active_sale s ON s.org=j.org AND s.id=j.sale AND s.actor=i.actor
 JOIN kb_sale_portal_state b ON b.org=j.org AND b.sale=j.sale AND b.actor=i.actor
 WHERE i.revoked IS NULL AND i.claimed IS NULL AND i.expires>unixepoch() AND s.contact IS NOT NULL
  AND b.state='reserved' AND b.ready=1 AND b.reconciled=1 AND b.paid BETWEEN 0 AND b.total
  AND EXISTS(SELECT 1 FROM kb_fin_member_access m WHERE m.org=i.org AND m.uid=i.actor
   AND m.role IN ('owner','admin','operator') AND coalesce(m.witness,'owner')=j.witness)
  AND (j.topic='invite' OR EXISTS(SELECT 1 FROM kb_connect_doc_ref r JOIN kb_journey_document d
   ON d.org=r.org AND d.sale=r.sale AND d.slot=r.slot AND d.kind=r.kind AND d.version=r.version
   WHERE r.attempt=j.attempt AND r.org=j.org AND r.sale=j.sale));
