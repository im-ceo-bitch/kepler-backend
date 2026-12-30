-- All receipts and milestones, ordered by accepted revision.
SELECT s.*,
 (SELECT json_group_array(json_object('id',id,'revision',revision,'action',action,'at',at,'slot',slot,'amountMinor',amount_minor))
  FROM (
   SELECT id,revision,action,at,slot,amount_minor FROM kb_active_sandbox_event e
   WHERE e.org=s.org AND e.sale=s.id ORDER BY revision
  )) AS history,
 (SELECT json_object('revision',revision,'action',action,'slot',slot,'amountMinor',amount_minor)
  FROM kb_active_sandbox_event e WHERE e.org=s.org AND e.sale=s.id AND e.id=?5) AS receipt
FROM kb_native_access a JOIN kb_active_sandbox_summary s ON s.org=a.org AND s.actor=a.uid
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role IN ('owner','admin','operator') AND s.id=?4
