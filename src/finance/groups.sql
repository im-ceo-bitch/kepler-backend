WITH costs AS (
 SELECT group_id,sum(amount) costs FROM kb_fin_event
 WHERE org=?3 AND group_id IS NOT NULL AND kind IN ('expense','settle') GROUP BY group_id
)
SELECT s.group_id id,coalesce((SELECT phase FROM kb_departure_stage z
 WHERE z.org=?3 AND z.departure=s.group_id),'planned') phase,max(s.title) title,min(s.start_day) startDay,sum(s.party) party,
 count(*) count,sum(s.total=s.paid) paidCount,sum(s.total) totalMinor,sum(s.paid) paidMinor,
 sum(s.total-s.paid) dueMinor,coalesce(max(c.costs),0)+coalesce(max(p.cost+p.fees-p.refunds),0) expenseMinor
 FROM kb_collection_balance s LEFT JOIN costs c ON s.group_id=c.group_id
 LEFT JOIN kb_pay_departure p ON p.org=s.org AND p.departure=s.group_id
 WHERE s.org=?3 AND EXISTS(SELECT 1 FROM kb_fin_permitted WHERE hash=?1 AND device=?2 AND org=?3 AND role='owner')
 GROUP BY s.group_id ORDER BY startDay DESC,id
