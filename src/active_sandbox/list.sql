UNION ALL
SELECT s.id,s.group_id,s.title,0 AS delivery_attention,s.category,s.party,s.unit_minor,
 s.revision,s.state,s.start_day,s.changed,s.has_contact,s.cash_paid,s.cash_due,
 0 AS reductionMinor,NULL AS cash_requested,s.mode,s.phase
FROM kb_native_access a JOIN kb_active_sandbox_summary s ON s.org=a.org AND s.actor=a.uid
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role IN ('owner','admin','operator')
