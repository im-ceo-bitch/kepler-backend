-- Isolated organization planning records, applied to HOTELS_DB after business02.sql.
-- Not an inventory reservation or an actual booking.
CREATE TABLE IF NOT EXISTS kb_planning(
 org TEXT NOT NULL REFERENCES kb_org(id),
 kind TEXT NOT NULL CHECK(kind IN ('product','departure')),
 id TEXT NOT NULL,
 revision INTEGER NOT NULL CHECK(revision>0),
 payload TEXT NOT NULL CHECK(json_valid(payload) AND length(payload)<=65536),
 changed INTEGER NOT NULL,
 PRIMARY KEY(org,kind,id)
);
CREATE INDEX IF NOT EXISTS kb_planning_recent ON kb_planning(org,changed DESC);
