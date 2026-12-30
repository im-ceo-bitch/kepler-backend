-- Active Sale document versions and invitation outbox. Append only, no changes to existing foundations.
CREATE TABLE IF NOT EXISTS kb_active_pdf(
 org TEXT NOT NULL, sale TEXT NOT NULL, slot INTEGER NOT NULL CHECK(slot BETWEEN 1 AND 20),
 version INTEGER NOT NULL CHECK(version>0), page_count INTEGER NOT NULL CHECK(page_count BETWEEN 1 AND 4),
 byte_count INTEGER NOT NULL CHECK(byte_count BETWEEN 1 AND 1250000), digest TEXT NOT NULL,
 ciphertext TEXT NOT NULL, created INTEGER NOT NULL DEFAULT (unixepoch()),
 PRIMARY KEY(org,sale,slot,version), FOREIGN KEY(org,sale) REFERENCES kb_active_sale(org,id)
);
CREATE TRIGGER IF NOT EXISTS kb_active_pdf_cancel AFTER UPDATE OF state ON kb_active_sale
 WHEN NEW.state='cancelled' AND OLD.state='draft'
 BEGIN DELETE FROM kb_active_pdf WHERE org=NEW.org AND sale=NEW.id; END;
CREATE TABLE IF NOT EXISTS kb_connect_invite(
 org TEXT NOT NULL, sale TEXT NOT NULL, id TEXT NOT NULL, actor TEXT NOT NULL,
 token_hash TEXT NOT NULL UNIQUE, token_cipher TEXT NOT NULL, created INTEGER NOT NULL DEFAULT (unixepoch()),
 expires INTEGER NOT NULL, revoked INTEGER, claimed INTEGER, claimant TEXT,
 PRIMARY KEY(org,sale,id), FOREIGN KEY(org,sale,actor) REFERENCES kb_active_sale(org,id,actor)
);
CREATE UNIQUE INDEX IF NOT EXISTS kb_connect_one_open ON kb_connect_invite(org,sale) WHERE revoked IS NULL AND claimed IS NULL;
CREATE INDEX IF NOT EXISTS kb_connect_created ON kb_connect_invite(org,sale,created);
CREATE TABLE IF NOT EXISTS kb_connect_delivery(
 org TEXT NOT NULL, sale TEXT NOT NULL, invite TEXT NOT NULL,
 channel TEXT NOT NULL CHECK(channel IN ('sms','email','whatsapp')),
 attempt TEXT NOT NULL UNIQUE, state TEXT NOT NULL DEFAULT 'pending' CHECK(state IN ('pending','blocked','sending','accepted','delivered','failed','unknown')),
 provider_id TEXT, changed INTEGER NOT NULL DEFAULT (unixepoch()),
 PRIMARY KEY(org,sale,invite,channel), FOREIGN KEY(org,sale,invite) REFERENCES kb_connect_invite(org,sale,id)
);
-- The future redeem flow must prove ownership of a verified contact in the
-- customer identity service; no public redeem or look-up route is provided here.
