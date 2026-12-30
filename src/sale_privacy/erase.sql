INSERT INTO kb_scan_event(org,sale,slot,revision,kind,method)
 SELECT s.org,s.id,t.slot,s.revision+1,'withdrawn','erase'
 FROM kb_active_sale s JOIN kb_scan_presence t ON t.org=s.org AND t.sale=s.id
 JOIN kb_native_access a ON a.org=s.org AND a.uid=s.actor
 WHERE a.hash=?1 AND a.device=?2 AND a.role IN ('owner','admin','operator')
   AND s.org=?3 AND s.id=?4 AND s.state IN ('draft','reserved')
   AND s.revision=CAST(?5 AS INTEGER) AND t.slot=CAST(?6 AS INTEGER)
   AND (t.jpeg=1 OR t.latest IS NOT NULL)
 RETURNING slot
