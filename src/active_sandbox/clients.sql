-- One common cursor for real and synthetic verified travelers. Only real
-- rows have a sealed data field. Names for synthetic rows are derived locally.
SELECT s.org,s.id,s.actor,s.revision,s.state,s.title,s.start_day,t.slot,t.data,
       s.changed,NULL AS mode,NULL AS phase
FROM kb_native_access a JOIN kb_active_sale s ON s.org=a.org AND s.actor=a.uid
JOIN kb_active_traveler t ON t.org=s.org AND t.sale=s.id
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role IN ('owner','admin','operator')
 AND s.state IN ('draft','reserved')
UNION ALL
SELECT s.org,s.id,s.actor,s.revision,s.state,s.title,s.start_day,t.slot,NULL,s.changed,s.mode,s.phase
FROM kb_native_access a JOIN kb_active_sandbox_summary s ON s.org=a.org AND s.actor=a.uid
JOIN kb_active_sandbox_event t ON t.org=s.org AND t.sale=s.id AND t.action='verify'
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role IN ('owner','admin','operator')
 AND s.state IN ('draft','reserved')
ORDER BY changed DESC,id,slot LIMIT 41 OFFSET CAST(?4 AS INTEGER)
