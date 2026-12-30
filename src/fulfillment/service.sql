WITH proofs AS MATERIALIZED (SELECT group_id,component FROM kb_fulfillment_proof WHERE org=?3 AND departure=?4),
 docs AS MATERIALIZED (
 SELECT x.group_id,CASE d.kind WHEN 'ticket' THEN 'flight' WHEN 'voucher' THEN 'hotel' WHEN 'visa' THEN 'visa' END AS component,
  count(*) AS documents
 FROM kb_fulfillment_document d JOIN kb_journey_person x ON x.org=d.org AND x.sale=d.sale AND x.slot=d.slot AND x.departure=d.departure
 WHERE d.org=?3 AND d.departure=?4 GROUP BY x.group_id,d.kind)
SELECT s.group_id AS groupID,s.groupName,s.component,s.people,s.dueDay,s.assignee,s.covered,
 p.group_id IS NOT NULL confirmed,coalesce(d.documents,0) documents
 FROM kb_fulfillment_service s LEFT JOIN proofs p USING(group_id,component) LEFT JOIN docs d USING(group_id,component)
 WHERE s.org=?3 AND s.departure=?4 AND EXISTS(SELECT 1 FROM kb_supplier_actor a
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role='owner')
 ORDER BY s.groupName,s.group_id,s.component
