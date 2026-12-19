-- Isolated workspace per organization. Local HOTELS_DB only.
CREATE TABLE IF NOT EXISTS kb_ops(
 org TEXT PRIMARY KEY REFERENCES kb_org(id), rev INTEGER NOT NULL CHECK(rev>0),
 data TEXT NOT NULL CHECK(json_valid(data)), changed INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS kb_receipts(
 org TEXT NOT NULL REFERENCES kb_org(id), actor TEXT NOT NULL, key TEXT NOT NULL,
 fingerprint TEXT NOT NULL, result TEXT NOT NULL, rev INTEGER NOT NULL,
 PRIMARY KEY(org,actor,key), UNIQUE(org,rev)
);
CREATE TABLE IF NOT EXISTS kb_files(
 org TEXT NOT NULL REFERENCES kb_org(id), id TEXT NOT NULL, content TEXT NOT NULL,
 PRIMARY KEY(org,id)
);
-- Only the separate trusted integration can supply confirmation evidence.
CREATE TABLE IF NOT EXISTS kb_evidence(
 org TEXT NOT NULL REFERENCES kb_org(id), booking TEXT NOT NULL, reference TEXT NOT NULL UNIQUE,
 terms TEXT NOT NULL, amount INTEGER NOT NULL CHECK(amount>0), currency TEXT NOT NULL,
 inventory_until INTEGER NOT NULL, paid INTEGER NOT NULL CHECK(paid IN(0,1)),
 PRIMARY KEY(org,booking)
);
