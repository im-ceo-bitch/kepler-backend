UPDATE kb_journey_person AS x SET attendance=?10,issue=nullif(?11,''),
 reporter=CASE WHEN ?11='' THEN NULL WHEN issue IS NULL THEN (SELECT uid FROM a) ELSE reporter END,
 editor=(SELECT uid FROM a),changed=unixepoch()
 WHERE x.org=?3 AND x.departure=?4 AND x.sale=?8 AND x.slot=CAST(?9 AS INTEGER) AND x.group_id IS NOT NULL
 AND EXISTS(SELECT 1 FROM a JOIN kb_active_sale s ON s.org=a.org AND s.group_id=a.departure
  WHERE s.id=x.sale AND s.state='reserved' AND (a.mode='manager' OR
   (a.mode='guide' AND x.group_id IN (SELECT group_id FROM mine)
     AND (x.issue IS NULL OR x.issue=?11))))
 RETURNING slot
