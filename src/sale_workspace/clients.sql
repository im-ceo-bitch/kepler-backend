-- No separate copy of PII. A card is a verified traveler linked by
-- organization, employee, sale and seat. Decrypt the requested page only.
SELECT s.org,s.id,s.actor,s.revision,s.state,s.title,s.start_day,t.slot,t.data
FROM kb_native_access a JOIN kb_active_sale s ON s.org=a.org AND s.actor=a.uid
JOIN kb_active_traveler t ON t.org=s.org AND t.sale=s.id
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role IN ('owner','admin','operator')
 AND s.state IN ('draft','reserved')
ORDER BY s.changed DESC,s.id,t.slot LIMIT 41 OFFSET CAST(?4 AS INTEGER)
