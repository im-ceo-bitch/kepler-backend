SELECT s.* FROM kb_fulfillment_line s WHERE s.org=?3 AND s.departure=?4 AND
 EXISTS(SELECT 1 FROM kb_supplier_actor a WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role='owner')
 ORDER BY s.paymentAt,s.cancelAt,s.id LIMIT 501
