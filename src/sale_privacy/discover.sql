SELECT s.org AS org,s.id AS sale,t.slot AS slot
 FROM kb_active_sale s JOIN kb_scan_presence t ON t.org=s.org AND t.sale=s.id
 WHERE s.state<>'cancelled' AND s.org=?3 AND s.id=?4 AND s.actor IN (
  SELECT a.uid FROM kb_native_access a WHERE a.hash=?1 AND a.device=?2 AND a.org=?3
  AND a.role IN ('owner','admin','operator'))
 AND (t.expires<=unixepoch() OR (t.expires IS NULL AND (t.jpeg=1 OR t.latest IS NOT NULL)))
 LIMIT 20
