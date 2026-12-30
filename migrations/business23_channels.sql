-- New rows only. No replay of WhatsApp messages created before deployment.
CREATE TABLE IF NOT EXISTS kb_telegram_link(
 org TEXT NOT NULL, sale TEXT NOT NULL, invite TEXT NOT NULL,
 slot INTEGER NOT NULL, traveler_version INTEGER NOT NULL,
 token_hash TEXT UNIQUE, proof TEXT, valid_until INTEGER, issued INTEGER NOT NULL DEFAULT(unixepoch()),
 chat_cipher TEXT, paired INTEGER, binding TEXT NOT NULL UNIQUE, bot TEXT NOT NULL,
 PRIMARY KEY(org,sale,invite),
 FOREIGN KEY(org,sale,invite) REFERENCES kb_connect_invite(org,sale,id) ON DELETE CASCADE,
 CHECK((length(token_hash)=64 AND token_hash IS NOT NULL AND proof IS NOT NULL AND valid_until IS NOT NULL
        AND chat_cipher IS NULL AND paired IS NULL) OR
       (token_hash IS NULL AND proof IS NULL AND valid_until IS NULL AND chat_cipher IS NOT NULL AND paired IS NOT NULL))
);
CREATE INDEX IF NOT EXISTS kb_telegram_expiry ON kb_telegram_link(valid_until);
CREATE TABLE IF NOT EXISTS kb_messenger_job(
 attempt TEXT PRIMARY KEY NOT NULL, org TEXT NOT NULL, sale TEXT NOT NULL, invite TEXT NOT NULL,
 channel TEXT NOT NULL CHECK(channel IN ('whatsapp','telegram')),binding TEXT,
 topic TEXT NOT NULL CHECK(topic IN ('invite','document')),
 witness TEXT NOT NULL,
 state TEXT NOT NULL CHECK(state IN ('pending','blocked','sending','accepted','delivered','failed','unknown','withdrawn')),
 provider_id TEXT, changed INTEGER NOT NULL DEFAULT(unixepoch()),
 due INTEGER NOT NULL DEFAULT(unixepoch()), probes INTEGER NOT NULL DEFAULT 0 CHECK(probes BETWEEN 0 AND 12),
 FOREIGN KEY(org,sale,invite) REFERENCES kb_connect_invite(org,sale,id),
 CHECK((channel='whatsapp')=(binding IS NULL))
);
CREATE INDEX IF NOT EXISTS kb_messenger_job_due ON kb_messenger_job(org,state,due);
CREATE INDEX IF NOT EXISTS kb_messenger_job_history ON kb_messenger_job(org,sale,invite,topic,channel,changed);
CREATE UNIQUE INDEX IF NOT EXISTS kb_messenger_doc_batch ON kb_messenger_job(org,sale,invite,channel)
 WHERE topic='document' AND state IN ('pending','blocked');
CREATE TRIGGER IF NOT EXISTS kb_messenger_job_new AFTER INSERT ON kb_connect_delivery
 WHEN NEW.channel='whatsapp' AND NEW.state='pending'
 BEGIN
  INSERT INTO kb_messenger_job(attempt,org,sale,invite,channel,topic,witness,state)
  SELECT NEW.attempt,NEW.org,NEW.sale,NEW.invite,NEW.channel,'invite',coalesce(m.witness,'owner'),NEW.state
   FROM kb_connect_invite i JOIN kb_fin_member_access m ON m.org=i.org AND m.uid=i.actor
   WHERE i.org=NEW.org AND i.sale=NEW.sale AND i.id=NEW.invite AND i.revoked IS NULL AND i.claimed IS NULL
    AND m.role IN ('owner','admin','operator') LIMIT 1;
 END;
CREATE TRIGGER IF NOT EXISTS kb_messenger_job_sync AFTER UPDATE OF state ON kb_connect_delivery
 WHEN NEW.channel='whatsapp'
 BEGIN
  UPDATE kb_messenger_job SET state=NEW.state,provider_id=NEW.provider_id,changed=NEW.changed,
   due=NEW.changed+iif(NEW.state='blocked',300,iif(NEW.state='pending',0,60))
   WHERE attempt=NEW.attempt AND org=NEW.org AND sale=NEW.sale AND invite=NEW.invite
    AND channel=NEW.channel AND topic='invite' AND state<>'withdrawn';
 END;
-- Delivery of document notices is coalesced per reservation. Each notice has
-- exact witnesses, so removing the last referenced upload suppresses the notice.
CREATE TABLE IF NOT EXISTS kb_messenger_doc_ref(
 attempt TEXT NOT NULL REFERENCES kb_messenger_job(attempt),
 org TEXT NOT NULL, sale TEXT NOT NULL, slot INTEGER NOT NULL, kind TEXT NOT NULL, version INTEGER NOT NULL,
 PRIMARY KEY(org,sale,slot,kind,version,attempt)
);
CREATE INDEX IF NOT EXISTS kb_messenger_doc_job ON kb_messenger_doc_ref(attempt);
CREATE TRIGGER IF NOT EXISTS kb_messenger_doc_new AFTER INSERT ON kb_journey_document
 BEGIN
  INSERT INTO kb_messenger_job(attempt,org,sale,invite,channel,binding,topic,witness,state,due)
  SELECT lower(hex(randomblob(4))||'-'||hex(randomblob(2))||'-4'||substr(hex(randomblob(2)),2)
   ||'-'||substr('89ab',1+(random() & 3),1)||substr(hex(randomblob(2)),2)||'-'||hex(randomblob(6))),
   j.org,j.sale,j.invite,j.channel,j.binding,'document',j.witness,'pending',unixepoch()+30
   FROM kb_messenger_job j JOIN kb_connect_invite i ON i.org=j.org AND i.sale=j.sale AND i.id=j.invite
   WHERE j.org=NEW.org AND j.sale=NEW.sale AND j.topic='invite' AND j.state IN ('accepted','delivered')
    AND i.revoked IS NULL AND i.claimed IS NULL AND i.expires>unixepoch()+30
    AND (j.channel='whatsapp' OR EXISTS(SELECT 1 FROM kb_telegram_link l WHERE l.binding=j.binding AND l.slot=NEW.slot))
   ON CONFLICT DO NOTHING;
  INSERT INTO kb_messenger_doc_ref(attempt,org,sale,slot,kind,version)
   SELECT j.attempt,NEW.org,NEW.sale,NEW.slot,NEW.kind,NEW.version FROM kb_messenger_job j
    WHERE j.org=NEW.org AND j.sale=NEW.sale AND j.topic='document' AND j.state IN ('pending','blocked')
    AND (j.channel='whatsapp' OR EXISTS(SELECT 1 FROM kb_telegram_link l WHERE l.binding=j.binding AND l.slot=NEW.slot))
   ON CONFLICT DO NOTHING;
 END;
CREATE TRIGGER IF NOT EXISTS kb_messenger_doc_remove AFTER DELETE ON kb_journey_document
 BEGIN
  DELETE FROM kb_messenger_doc_ref WHERE org=OLD.org AND sale=OLD.sale AND slot=OLD.slot AND kind=OLD.kind AND version=OLD.version;
  UPDATE kb_messenger_job SET state='withdrawn',changed=unixepoch()
   WHERE org=OLD.org AND sale=OLD.sale AND topic='document' AND state IN ('pending','blocked')
    AND NOT EXISTS(SELECT 1 FROM kb_messenger_doc_ref r WHERE r.attempt=kb_messenger_job.attempt);
 END;
CREATE TRIGGER IF NOT EXISTS kb_messenger_job_revoke AFTER UPDATE OF revoked,claimed ON kb_connect_invite
 WHEN NEW.revoked IS NOT NULL OR NEW.claimed IS NOT NULL
 BEGIN
  DELETE FROM kb_telegram_link WHERE org=NEW.org AND sale=NEW.sale AND invite=NEW.id;
  UPDATE kb_messenger_job SET state='withdrawn',changed=unixepoch()
   WHERE org=NEW.org AND sale=NEW.sale AND invite=NEW.id AND state IN ('pending','blocked');
 END;
-- A device session is deliberately not required. The exact employee grant
-- authorizing the job, the invitation and the payment gate must all remain live.
CREATE VIEW IF NOT EXISTS kb_messenger_live AS
 SELECT j.*,s.actor,s.id,s.contact,s.title,s.start_day,s.party,s.unit_minor,s.revision,
  b.paid AS cash_paid,b.total-b.paid AS cash_due,i.token_hash,i.token_cipher,l.chat_cipher,l.bot
 FROM kb_messenger_job j JOIN kb_connect_invite i ON i.org=j.org AND i.sale=j.sale AND i.id=j.invite
 JOIN kb_active_sale s ON s.org=j.org AND s.id=j.sale AND s.actor=i.actor
 JOIN kb_sale_portal_state b ON b.org=j.org AND b.sale=j.sale AND b.actor=i.actor
 LEFT JOIN kb_telegram_link l ON l.org=j.org AND l.sale=j.sale AND l.invite=j.invite AND l.binding=j.binding
 WHERE i.revoked IS NULL AND i.claimed IS NULL AND i.expires>unixepoch() AND s.contact IS NOT NULL
  AND b.state='reserved' AND b.ready=1 AND b.reconciled=1 AND b.paid BETWEEN 0 AND b.total
  AND EXISTS(SELECT 1 FROM kb_fin_member_access m WHERE m.org=i.org AND m.uid=i.actor
   AND m.role IN ('owner','admin','operator') AND coalesce(m.witness,'owner')=j.witness)
  AND (j.channel='whatsapp' OR (l.paired IS NOT NULL AND EXISTS(SELECT 1 FROM kb_active_traveler t
   WHERE t.org=l.org AND t.sale=l.sale AND t.slot=l.slot AND t.revision=l.traveler_version)))
  AND (j.topic='invite' OR EXISTS(SELECT 1 FROM kb_messenger_doc_ref r JOIN kb_fulfillment_document d
   ON d.org=r.org AND d.sale=r.sale AND d.slot=r.slot AND d.kind=r.kind AND d.version=r.version
   WHERE r.attempt=j.attempt AND r.org=j.org AND r.sale=j.sale AND (j.channel='whatsapp' OR r.slot=l.slot)));
CREATE INDEX IF NOT EXISTS kb_messenger_receipt ON kb_messenger_job(channel,provider_id);
CREATE TRIGGER IF NOT EXISTS kb_tg_paired AFTER UPDATE OF paired ON kb_telegram_link
 WHEN OLD.paired IS NULL AND NEW.paired IS NOT NULL
 BEGIN
  INSERT INTO kb_messenger_job(attempt,org,sale,invite,channel,binding,topic,witness,state)
  SELECT NEW.binding,NEW.org,NEW.sale,NEW.invite,'telegram',NEW.binding,'invite',coalesce(m.witness,'owner'),'pending'
  FROM kb_connect_invite i JOIN kb_fin_member_access m ON m.org=i.org AND m.uid=i.actor
  WHERE i.org=NEW.org AND i.sale=NEW.sale AND i.id=NEW.invite AND i.revoked IS NULL AND i.claimed IS NULL
   AND m.role IN ('owner','admin','operator') LIMIT 1;
 END;
CREATE TRIGGER IF NOT EXISTS kb_tg_stop AFTER DELETE ON kb_telegram_link
 BEGIN
  UPDATE kb_messenger_job SET state='withdrawn',changed=unixepoch()
   WHERE org=OLD.org AND sale=OLD.sale AND invite=OLD.invite AND binding=OLD.binding AND state IN ('pending','blocked');
 END;
CREATE TRIGGER IF NOT EXISTS kb_tg_contact AFTER UPDATE OF contact ON kb_active_sale
 WHEN NEW.contact IS NOT OLD.contact
 BEGIN DELETE FROM kb_telegram_link WHERE org=NEW.org AND sale=NEW.id; END;
CREATE TABLE IF NOT EXISTS kb_delivery_retry(
 attempt TEXT NOT NULL, seq INTEGER NOT NULL CHECK(seq BETWEEN 1 AND 3), request TEXT NOT NULL UNIQUE,
 actor TEXT NOT NULL, previous_provider TEXT, created INTEGER NOT NULL DEFAULT(unixepoch()),
 PRIMARY KEY(attempt,seq)
);
CREATE TRIGGER IF NOT EXISTS kb_delivery_resubmit AFTER INSERT ON kb_delivery_retry
 BEGIN
  UPDATE kb_connect_delivery SET state='pending',provider_id=NULL,changed=unixepoch()
   WHERE attempt=NEW.attempt AND state='failed';
  UPDATE kb_connect_job SET state='pending',provider_id=NULL,changed=unixepoch(),due=unixepoch(),probes=0
   WHERE attempt=NEW.attempt AND state IN ('pending','failed');
  UPDATE kb_messenger_job SET state='pending',provider_id=NULL,changed=unixepoch(),due=unixepoch()
   WHERE attempt=NEW.attempt AND state='failed';
 END;

-- Discard unconsumed challenges on logout. A successful pairing no longer
-- carries a reference to a proof, so normal guest sign-out keeps consent.
CREATE INDEX IF NOT EXISTS kb_telegram_proof ON kb_telegram_link(proof) WHERE proof IS NOT NULL;
CREATE TRIGGER IF NOT EXISTS kb_tg_logout AFTER UPDATE OF access_hash ON kb_trip_proof
 WHEN NEW.access_hash IS NULL
 BEGIN DELETE FROM kb_telegram_link WHERE proof=OLD.challenge; END;
CREATE TRIGGER IF NOT EXISTS kb_tg_expire AFTER DELETE ON kb_trip_proof
 BEGIN DELETE FROM kb_telegram_link WHERE proof=OLD.challenge; END;
CREATE TRIGGER IF NOT EXISTS kb_tg_revision AFTER UPDATE OF revision ON kb_active_traveler
 WHEN NEW.revision<>OLD.revision
 BEGIN DELETE FROM kb_telegram_link WHERE org=OLD.org AND sale=OLD.sale AND slot=OLD.slot; END;
CREATE TRIGGER IF NOT EXISTS kb_tg_removed AFTER DELETE ON kb_active_traveler
 BEGIN DELETE FROM kb_telegram_link WHERE org=OLD.org AND sale=OLD.sale AND slot=OLD.slot; END;

-- A signed terminal event may reach us before the response to /messages.
-- Only retain a short-lived, address-free receipt while a request is in flight.
CREATE INDEX IF NOT EXISTS kb_wa_provider ON kb_connect_delivery(provider_id) WHERE channel='whatsapp';
CREATE TABLE IF NOT EXISTS kb_wa_receipt(
 provider_id TEXT PRIMARY KEY NOT NULL CHECK(length(provider_id) BETWEEN 1 AND 512),
 state TEXT NOT NULL CHECK(state IN ('failed','delivered')),
 scope TEXT NOT NULL, created INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE INDEX IF NOT EXISTS kb_wa_receipt_age ON kb_wa_receipt(created);
CREATE TRIGGER IF NOT EXISTS kb_wa_received AFTER INSERT ON kb_wa_receipt
 BEGIN
  UPDATE kb_connect_delivery SET state=NEW.state,changed=unixepoch()
   WHERE channel='whatsapp' AND provider_id=NEW.provider_id AND state IN ('accepted','unknown')
    AND org IN (SELECT value FROM json_each(NEW.scope));
  UPDATE kb_messenger_job SET state=NEW.state,changed=unixepoch()
   WHERE channel='whatsapp' AND topic='document' AND provider_id=NEW.provider_id
    AND state IN ('accepted','unknown') AND org IN (SELECT value FROM json_each(NEW.scope));
  DELETE FROM kb_wa_receipt WHERE provider_id=NEW.provider_id AND (
    EXISTS(SELECT 1 FROM kb_connect_delivery WHERE channel='whatsapp' AND provider_id=NEW.provider_id)
    OR EXISTS(SELECT 1 FROM kb_messenger_job WHERE channel='whatsapp' AND provider_id=NEW.provider_id));
 END;
CREATE TRIGGER IF NOT EXISTS kb_wa_early AFTER UPDATE OF state ON kb_messenger_job
 WHEN NEW.channel='whatsapp' AND NEW.state IN ('accepted','unknown') AND NEW.provider_id IS NOT NULL
 AND EXISTS(SELECT 1 FROM kb_wa_receipt r WHERE r.provider_id=NEW.provider_id AND r.created>unixepoch()-120
   AND NEW.org IN (SELECT value FROM json_each(r.scope)))
 BEGIN
  UPDATE kb_connect_delivery SET state=(SELECT state FROM kb_wa_receipt WHERE provider_id=NEW.provider_id),changed=unixepoch()
   WHERE NEW.topic='invite' AND attempt=NEW.attempt AND state IN ('accepted','unknown');
  UPDATE kb_messenger_job SET state=(SELECT state FROM kb_wa_receipt WHERE provider_id=NEW.provider_id),changed=unixepoch()
   WHERE attempt=NEW.attempt AND state IN ('accepted','unknown');
  DELETE FROM kb_wa_receipt WHERE provider_id=NEW.provider_id;
 END;

-- Single actor-scoped list hint. Delivery problems must not alter the price,
-- reservation revision or the contact an employee is editing on another device.
CREATE VIEW IF NOT EXISTS kb_delivery_issue AS
 SELECT x.org,x.sale,x.invite FROM kb_connect_delivery x
 WHERE x.state IN ('failed','unknown','blocked')
 UNION ALL
 SELECT j.org,j.sale,j.invite FROM kb_connect_job j
 WHERE j.topic='document' AND j.state IN ('failed','unknown','blocked')
 AND j.rowid=(SELECT max(k.rowid) FROM kb_connect_job k
   WHERE k.org=j.org AND k.sale=j.sale AND k.invite=j.invite AND k.channel=j.channel AND k.topic=j.topic)
 AND EXISTS(SELECT 1 FROM kb_fulfillment_doc_notice n
   WHERE n.attempt=j.attempt AND n.org=j.org AND n.sale=j.sale)
 UNION ALL
 SELECT j.org,j.sale,j.invite FROM kb_messenger_job j
 WHERE (j.channel='telegram' OR j.topic='document') AND j.state IN ('failed','unknown','blocked')
 AND j.rowid=(SELECT max(k.rowid) FROM kb_messenger_job k
   WHERE k.org=j.org AND k.sale=j.sale AND k.invite=j.invite AND k.channel=j.channel AND k.topic=j.topic)
 AND EXISTS(SELECT 1 FROM kb_messenger_live n WHERE n.attempt=j.attempt);

CREATE TRIGGER IF NOT EXISTS kb_issue_invite AFTER UPDATE OF state ON kb_connect_delivery
 WHEN (OLD.state IN ('failed','unknown','blocked'))<>(NEW.state IN ('failed','unknown','blocked'))
 BEGIN
   UPDATE kb_sale_clock SET revision=revision+1 WHERE org=NEW.org
    AND actor=(SELECT actor FROM kb_active_sale WHERE org=NEW.org AND id=NEW.sale);
 END;
CREATE TRIGGER IF NOT EXISTS kb_issue_docs AFTER UPDATE OF state ON kb_connect_job
 WHEN NEW.topic='document' AND (OLD.state IN ('failed','unknown','blocked'))<>(NEW.state IN ('failed','unknown','blocked'))
 BEGIN
   UPDATE kb_sale_clock SET revision=revision+1 WHERE org=NEW.org
    AND actor=(SELECT actor FROM kb_active_sale WHERE org=NEW.org AND id=NEW.sale);
 END;
CREATE TRIGGER IF NOT EXISTS kb_issue_messages AFTER UPDATE OF state ON kb_messenger_job
 WHEN (NEW.topic='document' OR NEW.channel='telegram')
 AND (OLD.state IN ('failed','unknown','blocked'))<>(NEW.state IN ('failed','unknown','blocked'))
 BEGIN
   UPDATE kb_sale_clock SET revision=revision+1 WHERE org=NEW.org
    AND actor=(SELECT actor FROM kb_active_sale WHERE org=NEW.org AND id=NEW.sale);
 END;
CREATE TRIGGER IF NOT EXISTS kb_issue_revoked AFTER UPDATE OF revoked,claimed ON kb_connect_invite
 BEGIN
   UPDATE kb_sale_clock SET revision=revision+1 WHERE org=NEW.org AND actor=NEW.actor;
 END;
CREATE TRIGGER IF NOT EXISTS kb_issue_unlinked AFTER DELETE ON kb_telegram_link
 BEGIN
   UPDATE kb_sale_clock SET revision=revision+1 WHERE org=OLD.org
    AND actor=(SELECT actor FROM kb_active_sale WHERE org=OLD.org AND id=OLD.sale);
 END;
