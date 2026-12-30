-- Never depend on this sweep to *deny* reads. Recheck the current row at write
-- time so delayed maintenance cannot delete a freshly granted replacement.
INSERT INTO kb_scan_event(org,sale,slot,revision,kind,method,days)
 SELECT s.org,s.id,t.slot,s.revision+1,
   CASE WHEN t.expires IS NULL THEN 'quarantined' ELSE 'expired' END,
   CASE WHEN t.expires IS NULL THEN 'legacy' ELSE 'erase' END,
   CASE WHEN t.expires IS NULL THEN 30 ELSE 0 END
 FROM kb_scan_presence t JOIN kb_active_sale s ON t.org=s.org AND t.sale=s.id
 WHERE t.org=?1 AND t.sale=?2 AND t.slot=CAST(?3 AS INTEGER) AND s.state<>'cancelled'
 AND (t.expires<=unixepoch() OR (t.expires IS NULL AND (t.jpeg=1 OR t.latest IS NOT NULL)))
