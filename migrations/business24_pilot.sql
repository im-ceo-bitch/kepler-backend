-- No grants are shipped. Only a reviewed, time-limited scope can take on
-- new supplier obligations. Existing receipts and exit paths stay available.
CREATE TABLE IF NOT EXISTS kb_pilot_scope (
 country TEXT NOT NULL CHECK(country GLOB '[A-Z][A-Z]'),
 agency TEXT NOT NULL CHECK(length(agency)>0),
 supplier TEXT NOT NULL CHECK(length(supplier)>0 AND supplier<>agency),
 component TEXT NOT NULL CHECK(component IN ('hotel','flight','transfer','meal','guide','visa','ziyarat','other')),
 mode TEXT NOT NULL CHECK(mode IN ('manual','hybrid','iumrah')),
 approved_at INTEGER NOT NULL CHECK(typeof(approved_at)='integer' AND approved_at>0),
 enabled_until INTEGER NOT NULL CHECK(typeof(enabled_until)='integer' AND enabled_until BETWEEN approved_at+1 AND approved_at+604800),
 evidence TEXT NOT NULL CHECK(length(evidence)=64 AND evidence NOT GLOB '*[^0-9a-f]*'),
 revoked INTEGER NOT NULL DEFAULT 0 CHECK(revoked IN (0,1)),
 PRIMARY KEY(country,agency,supplier,component,mode)
);
CREATE VIEW IF NOT EXISTS kb_pilot_access AS
 SELECT g.agency,g.supplier,g.component,d.departure
 FROM kb_pilot_scope g
 JOIN kb_portal_country c ON c.org=g.agency
 JOIN kb_departure_ops d ON d.org=g.agency AND json_extract(d.payload,'$.mode')=g.mode
 WHERE g.country=CASE WHEN c.name IN ('UZ','UZB','860','UZBEKISTAN','Узбекистан','УЗБЕКИСТАН') THEN 'UZ'
                     WHEN c.name GLOB '[A-Z][A-Z]' THEN c.name END
   AND g.revoked=0 AND g.approved_at<=unixepoch() AND unixepoch()<g.enabled_until;
