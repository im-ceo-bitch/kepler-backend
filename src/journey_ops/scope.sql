SELECT m.org,m.uid,m.token,?4 AS departure,c.revision,coalesce(z.phase,'planned') phase,
 CASE WHEN ?5='guide' OR (m.guide=1 AND m.manager=0 AND m.sales=0) THEN 'guide'
      WHEN m.manager=1 THEN 'manager' ELSE 'operator' END AS mode
 FROM kb_staff_departure m
 LEFT JOIN kb_journey_current c ON c.org=m.org AND c.departure=?4
 LEFT JOIN kb_departure_stage z ON z.org=m.org AND z.departure=?4
 WHERE m.hash=?1 AND m.device=?2 AND m.org=?3 AND (
   (?5='staff' AND (m.manager=1 OR (m.sales=1 AND EXISTS(
    SELECT 1 FROM kb_active_sale s WHERE s.org=m.org AND s.group_id=?4
      AND s.actor=m.uid AND s.state='reserved'))))
   OR (coalesce(z.phase,'planned') NOT IN ('returned','closed') AND (?5='guide' OR (m.guide=1 AND m.manager=0 AND m.sales=0))
    AND (m.guide=1 OR (m.explicit_duties=0 AND (m.manager=1 OR m.role='operator')))
    AND EXISTS(SELECT 1 FROM kb_departure_ops b,json_each(b.payload,'$.tasks') j
      WHERE b.org=m.org AND b.departure=?4 AND json_extract(j.value,'$.component')='guide'
      AND json_extract(j.value,'$.assigneeID')=m.uid AND json_extract(j.value,'$.memberToken')=m.token
      AND json_extract(j.value,'$.groupID') IS NOT NULL)))
