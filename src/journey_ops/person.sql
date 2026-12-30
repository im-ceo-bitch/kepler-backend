INSERT INTO kb_journey_person(org,departure,sale,slot,group_id,lodging,share,editor)
 SELECT a.org,a.departure,r.id,r.slot,nullif(?10,''),?11,CAST(?12 AS INTEGER),a.uid
 FROM a JOIN kb_journey_roster r ON r.org=a.org AND r.departure=a.departure
 WHERE (a.mode='manager' OR (a.mode='operator' AND r.actor=a.uid))
  AND r.id=?8 AND r.slot=CAST(?9 AS INTEGER)
  AND (r.group_id IS nullif(?10,'') OR (r.issue IS NULL AND (a.mode='manager' OR r.attendance='unknown')))
  AND (?10='' OR EXISTS(SELECT 1 FROM kb_journey_groups g
    WHERE g.org=a.org AND g.departure=a.departure AND g.group_id=?10
    AND (r.group_id=?10 OR g.assigned<g.seats)))
 ON CONFLICT(org,sale,slot) DO UPDATE SET group_id=excluded.group_id,lodging=excluded.lodging,
   attendance=CASE WHEN excluded.group_id IS kb_journey_person.group_id THEN kb_journey_person.attendance ELSE 'unknown' END,
   share=excluded.share,editor=excluded.editor,changed=unixepoch()
 RETURNING slot
