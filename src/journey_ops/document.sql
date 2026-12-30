SELECT d.departure,d.version,d.pages,d.cipher
 FROM kb_journey_document d JOIN kb_active_sale s ON s.org=d.org AND s.id=d.sale AND s.group_id=d.departure
 JOIN kb_journey_current c ON c.org=d.org AND c.departure=d.departure
 WHERE d.org=?1 AND d.sale=?2 AND d.slot=CAST(?3 AS INTEGER) AND d.kind=?4 AND d.version=CAST(?5 AS INTEGER)
 AND s.state='reserved'
 AND EXISTS(SELECT 1 FROM kb_fulfillment_document v WHERE v.org=d.org AND v.sale=d.sale
    AND v.slot=d.slot AND v.kind=d.kind AND v.version=d.version)
