SELECT r.departure,r.lodging,g.name,g.group_id,g.details,g.guide_binding,g.binding,
 (SELECT json_group_array(json_object('kind',d.kind,'version',d.version,'pages',d.pages,'issuedAt',d.issued_at))
  FROM kb_fulfillment_document d WHERE d.org=r.org AND d.departure=r.departure
    AND d.sale=r.id AND d.slot=r.slot) AS documents
 FROM kb_journey_roster r JOIN kb_journey_current c ON c.org=r.org AND c.departure=r.departure
 LEFT JOIN kb_journey_schedule g ON g.org=r.org AND g.departure=r.departure AND g.group_id=r.group_id
 WHERE r.org=?1 AND r.id=?2 AND r.slot=CAST(?3 AS INTEGER)
