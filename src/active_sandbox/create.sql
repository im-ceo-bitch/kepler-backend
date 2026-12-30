INSERT INTO kb_active_sandbox(org,id,actor,mode,party)
SELECT a.org,?4,a.uid,?5,CAST(?6 AS INTEGER) FROM kb_native_access a
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role IN ('owner','admin','operator')
 AND NOT EXISTS(SELECT 1 FROM kb_active_sale s WHERE s.org=a.org AND s.id=?4)
 AND (SELECT count(*) FROM kb_active_sandbox s WHERE s.org=a.org AND s.actor=a.uid AND s.phase='draft')<100
ON CONFLICT(org,id) DO NOTHING
