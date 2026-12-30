INSERT INTO kb_journey_document_log(org,departure,sale,slot,kind,version,action,actor)
 SELECT a.org,a.departure,r.id,r.slot,d.kind,d.version,'revoke',a.uid
 FROM a JOIN kb_journey_roster r ON r.org=a.org AND r.departure=a.departure
 JOIN kb_journey_document d ON d.org=r.org AND d.sale=r.id AND d.slot=r.slot AND d.departure=r.departure
 WHERE (a.mode='manager' OR (a.mode='operator' AND r.actor=a.uid))
 AND r.id=?8 AND r.slot=CAST(?9 AS INTEGER) AND d.kind=?10 AND d.version=CAST(?11 AS INTEGER)
 RETURNING version
