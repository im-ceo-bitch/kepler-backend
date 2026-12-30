SELECT r.org,r.id,r.actor,r.slot,r.data,r.verified,r.group_id,r.issue,
 CASE WHEN a.mode<>'guide' THEN (SELECT json_group_array(d.kind) FROM kb_journey_document d
   WHERE d.org=r.org AND d.sale=r.id AND d.slot=r.slot) END AS existing
 FROM a JOIN kb_journey_roster r ON r.org=a.org AND r.departure=a.departure
 WHERE r.id=?8 AND r.slot=CAST(?9 AS INTEGER) AND
 (a.mode='manager' OR (a.mode='operator' AND r.actor=a.uid)
  OR (a.mode='guide' AND r.group_id IN (SELECT group_id FROM mine)))
