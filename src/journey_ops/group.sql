INSERT INTO kb_journey_group(org,departure,group_id,details,guide_binding,editor)
 SELECT a.org,a.departure,g.group_id,?9,CASE WHEN ?10='1' THEN g.binding END,a.uid
 FROM a JOIN kb_journey_schedule g ON g.org=a.org AND g.departure=a.departure
 WHERE a.mode='manager' AND g.group_id=?8 AND (?10='0' OR g.binding IS NOT NULL)
 ON CONFLICT(org,departure,group_id) DO UPDATE SET details=excluded.details,
  guide_binding=excluded.guide_binding,editor=excluded.editor,changed=unixepoch()
 RETURNING group_id
