-- Private employee-scoped drafts and internal reservations; no supplier or payment confirmation.
CREATE TABLE IF NOT EXISTS kb_active_sale(
 org TEXT NOT NULL REFERENCES kb_org(id), id TEXT NOT NULL, actor TEXT NOT NULL REFERENCES kb_people(uid),
 group_id TEXT NOT NULL, group_revision INTEGER NOT NULL, product_id TEXT NOT NULL,
 title TEXT NOT NULL, category TEXT NOT NULL, start_day INTEGER NOT NULL, deadline_day INTEGER NOT NULL,
 party INTEGER NOT NULL CHECK(party BETWEEN 1 AND 20), unit_minor INTEGER NOT NULL CHECK(unit_minor>0),
 capacity INTEGER NOT NULL CHECK(capacity>=party), revision INTEGER NOT NULL DEFAULT 1,
 state TEXT NOT NULL DEFAULT 'draft' CHECK(state IN ('draft','reserved','cancelled')),
 contact TEXT, changed INTEGER NOT NULL DEFAULT (unixepoch()),
 PRIMARY KEY(org,id), UNIQUE(org,id,actor)
);
CREATE INDEX IF NOT EXISTS kb_active_sale_actor ON kb_active_sale(org,actor,changed);
CREATE INDEX IF NOT EXISTS kb_active_sale_capacity ON kb_active_sale(org,group_id,state);
CREATE TABLE IF NOT EXISTS kb_active_traveler(
 org TEXT NOT NULL, sale TEXT NOT NULL, slot INTEGER NOT NULL CHECK(slot BETWEEN 1 AND 20),
 data TEXT NOT NULL, document TEXT, revision INTEGER NOT NULL,
 PRIMARY KEY(org,sale,slot), FOREIGN KEY(org,sale) REFERENCES kb_active_sale(org,id)
);
CREATE TRIGGER IF NOT EXISTS kb_active_traveler_insert AFTER INSERT ON kb_active_traveler
 BEGIN UPDATE kb_active_sale SET revision=revision+1,changed=unixepoch() WHERE org=NEW.org AND id=NEW.sale; END;
CREATE TRIGGER IF NOT EXISTS kb_active_traveler_update AFTER UPDATE ON kb_active_traveler
 BEGIN UPDATE kb_active_sale SET revision=revision+1,changed=unixepoch() WHERE org=NEW.org AND id=NEW.sale; END;
CREATE TRIGGER IF NOT EXISTS kb_active_sale_cancel AFTER UPDATE OF state ON kb_active_sale
 WHEN NEW.state='cancelled' AND OLD.state='draft'
 BEGIN DELETE FROM kb_active_traveler WHERE org=NEW.org AND sale=NEW.id; END;
CREATE TABLE IF NOT EXISTS kb_active_pay(
 org TEXT NOT NULL, sale TEXT NOT NULL, tenant TEXT NOT NULL, deposit INTEGER NOT NULL,
 contract TEXT NOT NULL, PRIMARY KEY(org,sale), FOREIGN KEY(org,sale) REFERENCES kb_active_sale(org,id)
);
