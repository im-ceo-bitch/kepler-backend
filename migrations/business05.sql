-- HOTELS_DB. Do not share the test DB with production.
CREATE TABLE IF NOT EXISTS kb_gateway(
 org TEXT NOT NULL REFERENCES kb_org(id),booking TEXT NOT NULL,tenant TEXT NOT NULL,
 travel_id TEXT NOT NULL UNIQUE,environment TEXT NOT NULL CHECK(environment='sandbox'),
 terms TEXT NOT NULL,amount INTEGER NOT NULL CHECK(amount>0),currency TEXT NOT NULL CHECK(currency='USD'),
 until_s INTEGER NOT NULL, PRIMARY KEY(org,booking)
);
CREATE TABLE IF NOT EXISTS kb_job(
 id TEXT PRIMARY KEY,org TEXT NOT NULL,booking TEXT NOT NULL,service TEXT NOT NULL,provider TEXT NOT NULL,
 command TEXT NOT NULL CHECK(json_valid(command)),state TEXT NOT NULL DEFAULT 'ready'
 CHECK(state IN('ready','leased','ok','failed','expired','review')),
 attempt INTEGER NOT NULL DEFAULT 0,due INTEGER NOT NULL DEFAULT 0,lease TEXT,lease_until INTEGER,
 ref TEXT,valid_until INTEGER, UNIQUE(org,booking,service),UNIQUE(provider,ref),
 FOREIGN KEY(org,booking) REFERENCES kb_gateway(org,booking)
);
CREATE INDEX IF NOT EXISTS kb_job_queue ON kb_job(provider,state,due);
CREATE TABLE IF NOT EXISTS kb_event(
 provider TEXT NOT NULL,id TEXT NOT NULL,job TEXT NOT NULL REFERENCES kb_job(id),
 digest TEXT NOT NULL,received INTEGER NOT NULL,PRIMARY KEY(provider,id)
);
CREATE VIEW IF NOT EXISTS kb_active_jobs AS
 SELECT j.*,g.tenant,g.travel_id,g.until_s,g.amount,g.currency,g.terms
 FROM kb_job j JOIN kb_gateway g USING(org,booking) JOIN kb_ops s ON s.org=g.org
 JOIN kb_org o ON o.id=g.org
 WHERE o.legal='verified' AND g.until_s>unixepoch()
 AND json_extract(s.data,'$.bookings."'||j.booking||'".status')='held';
CREATE VIEW IF NOT EXISTS kb_payable AS
 SELECT org,booking,min(valid_until) inventory_until FROM kb_active_jobs
 WHERE service!='payments' GROUP BY org,booking
 HAVING count(*)=sum(CASE WHEN state='ok' AND valid_until>unixepoch() THEN 1 ELSE 0 END);
