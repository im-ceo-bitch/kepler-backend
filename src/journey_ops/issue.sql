INSERT INTO kb_journey_document(org,departure,sale,slot,kind,version,pages,cipher,editor)
 SELECT a.org,a.departure,r.id,r.slot,?10,a.revision+1+
    EXISTS(SELECT 1 FROM kb_journey_document d WHERE d.org=r.org AND d.sale=r.id AND d.slot=r.slot AND d.kind=?10),
    CAST(?11 AS INTEGER),?12,a.uid
 FROM a JOIN kb_journey_roster r ON r.org=a.org AND r.departure=a.departure
 WHERE (a.mode='manager' OR (a.mode='operator' AND r.actor=a.uid))
 AND r.id=?8 AND r.slot=CAST(?9 AS INTEGER) AND r.verified=1 AND r.data=?13
 ON CONFLICT(org,sale,slot,kind) DO NOTHING RETURNING version,version AS issuedRevision
