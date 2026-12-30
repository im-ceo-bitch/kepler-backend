SELECT a.uid AS actor,coalesce(c.revision,0) AS revision
FROM kb_native_access a LEFT JOIN kb_sale_clock c ON c.org=a.org AND c.actor=a.uid
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role IN ('owner','admin','operator')
