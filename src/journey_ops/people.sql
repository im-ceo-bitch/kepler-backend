SELECT r.org,r.id,r.actor,r.slot,r.data,r.verified,r.group_id,r.lodging,r.share,r.attendance,r.issue,
 CASE WHEN a.mode='guide' THEN '[]' ELSE
   (SELECT json_group_array(json_object('kind',d.kind,'version',d.version,'pages',d.pages,'issuedAt',d.issued_at))
    FROM kb_fulfillment_document d WHERE d.org=r.org AND d.departure=r.departure
      AND d.sale=r.id AND d.slot=r.slot) END AS documents,
 CASE WHEN a.mode<>'guide' AND json_extract(b.payload,'$.mode')='iumrah' THEN
   (SELECT json_group_array(e.kind) FROM kb_fulfillment_eligible e
     WHERE e.org=r.org AND e.departure=r.departure AND e.sale=r.id AND e.slot=r.slot) END AS allowed,
 CASE WHEN a.mode<>'guide' OR r.share=1 THEN r.contact END AS contact
 FROM a JOIN kb_journey_roster r ON r.org=a.org AND r.departure=a.departure
 JOIN kb_departure_ops b ON b.org=a.org AND b.departure=a.departure
 WHERE a.mode='manager' OR (a.mode='operator' AND r.actor=a.uid)
  OR (a.mode='guide' AND r.group_id IN (SELECT group_id FROM mine))
 ORDER BY r.id,r.slot LIMIT 41 OFFSET CAST(?8 AS INTEGER)
