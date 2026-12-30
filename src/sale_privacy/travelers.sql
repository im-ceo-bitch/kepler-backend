SELECT t.slot,t.data,t.jpeg,t.latest,t.expires,t.readable,t.verified,
 CASE WHEN t.jpeg OR t.latest IS NOT NULL THEN 1 ELSE 0 END AS attached,
 CASE WHEN t.jpeg OR t.latest IS NOT NULL THEN coalesce(t.quarantined,1) ELSE 0 END AS quarantine
 FROM kb_scan_presence t JOIN kb_active_sale s ON s.org=t.org AND s.id=t.sale
 JOIN kb_native_access a ON a.org=s.org AND a.uid=s.actor
 WHERE a.hash=?1 AND a.device=?2 AND a.role IN ('owner','admin','operator')
 AND s.org=?3 AND s.id=?4 AND s.state<>'cancelled' ORDER BY t.slot
