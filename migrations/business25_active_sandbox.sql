-- Employee-private simulations. Only the workspace watermark is shared with
-- real sales. No contact, passport, inventory, supplier or ledger references.
CREATE TABLE IF NOT EXISTS kb_active_sandbox (
 org TEXT NOT NULL REFERENCES kb_org(id),
 id TEXT NOT NULL CHECK(length(id)=36 AND substr(id,1,9)='f17e5a1e-'),
 actor TEXT NOT NULL REFERENCES kb_people(uid),
 mode TEXT NOT NULL CHECK(mode IN ('manual','hybrid','iumrah')),
 party INTEGER NOT NULL CHECK(party BETWEEN 1 AND 20),
 start_day INTEGER NOT NULL DEFAULT (CAST((unixepoch()+10800)/86400 AS INTEGER)+30),
 phase TEXT NOT NULL DEFAULT 'draft' CHECK(phase IN ('draft','reserved','documents','gathering','departed','returned','audited','closed','cancelled')),
 has_contact INTEGER NOT NULL DEFAULT 0 CHECK(has_contact IN (0,1)),
 cash_minor INTEGER NOT NULL DEFAULT 0 CHECK(cash_minor>=0),
 online_minor INTEGER NOT NULL DEFAULT 0 CHECK(online_minor>=0),
 revision INTEGER NOT NULL DEFAULT 1 CHECK(revision>=1),
 changed INTEGER NOT NULL DEFAULT (unixepoch()),
 CHECK(cash_minor+online_minor<=party*150000),
 PRIMARY KEY(org,id)
);
CREATE INDEX IF NOT EXISTS kb_active_sandbox_actor ON kb_active_sandbox(org,actor,changed DESC,id);

-- The command ID, payload and accepted revision form an immutable receipt.
CREATE TABLE IF NOT EXISTS kb_active_sandbox_event (
 org TEXT NOT NULL,
 sale TEXT NOT NULL,
 id TEXT NOT NULL CHECK(length(id)=36),
 revision INTEGER NOT NULL CHECK(revision>1),
 action TEXT NOT NULL CHECK(action IN ('contact','verify','reserve','cancel','cash','online','direct','order','confirm','pay','reconcile','documents','gather','depart','return','audit','close')),
 amount_minor INTEGER,
 slot INTEGER,
 at INTEGER NOT NULL DEFAULT (unixepoch()),
 CHECK(CASE WHEN action IN ('cash','online') THEN amount_minor IS NOT NULL AND amount_minor>0 ELSE amount_minor IS NULL END),
 CHECK(CASE WHEN action='verify' THEN slot IS NOT NULL AND slot BETWEEN 1 AND 20 ELSE slot IS NULL END),
 PRIMARY KEY(org,sale,id),
 UNIQUE(org,sale,revision),
 FOREIGN KEY(org,sale) REFERENCES kb_active_sandbox(org,id) ON DELETE CASCADE
);
CREATE UNIQUE INDEX IF NOT EXISTS kb_active_sandbox_step ON kb_active_sandbox_event(org,sale,action,coalesce(slot,0))
 WHERE action NOT IN ('cash','online');

CREATE TRIGGER IF NOT EXISTS kb_active_sandbox_created AFTER INSERT ON kb_active_sandbox
 BEGIN
 INSERT INTO kb_sale_clock(org,actor,revision) VALUES(NEW.org,NEW.actor,1)
 ON CONFLICT(org,actor) DO UPDATE SET revision=revision+1;
 END;
CREATE TRIGGER IF NOT EXISTS kb_active_sandbox_applied AFTER INSERT ON kb_active_sandbox_event
 BEGIN
 UPDATE kb_active_sandbox
 SET revision=NEW.revision,changed=NEW.at,
     phase=CASE NEW.action WHEN 'reserve' THEN 'reserved' WHEN 'cancel' THEN 'cancelled'
       WHEN 'documents' THEN 'documents' WHEN 'gather' THEN 'gathering' WHEN 'depart' THEN 'departed'
       WHEN 'return' THEN 'returned' WHEN 'audit' THEN 'audited' WHEN 'close' THEN 'closed' ELSE phase END,
     has_contact=CASE WHEN NEW.action='contact' THEN 1 ELSE has_contact END,
     cash_minor=cash_minor+CASE WHEN NEW.action='cash' THEN NEW.amount_minor ELSE 0 END,
     online_minor=online_minor+CASE WHEN NEW.action='online' THEN NEW.amount_minor ELSE 0 END
 WHERE org=NEW.org AND id=NEW.sale AND revision=NEW.revision-1
   AND phase NOT IN ('cancelled','closed') AND (NEW.slot IS NULL OR NEW.slot<=party);
 SELECT CASE WHEN changes()<>1 THEN RAISE(ABORT,'stale sandbox command') END;
 INSERT INTO kb_sale_clock(org,actor,revision)
 SELECT org,actor,1 FROM kb_active_sandbox WHERE org=NEW.org AND id=NEW.sale
 ON CONFLICT(org,actor) DO UPDATE SET revision=revision+1;
 END;

CREATE VIEW IF NOT EXISTS kb_active_sandbox_summary AS
 SELECT s.*,upper(s.id) AS group_id,'Умра · Комфорт' AS title,'comfort' AS category,150000 AS unit_minor,
  CASE WHEN phase IN ('draft','cancelled') THEN phase ELSE 'reserved' END AS state,
  cash_minor+online_minor AS cash_paid,party*150000-cash_minor-online_minor AS cash_due
 FROM kb_active_sandbox s;
