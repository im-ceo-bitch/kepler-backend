-- Isolated, personal simulation totals. No entry ever reaches kb_fin_event.
SELECT coalesce((SELECT c.revision FROM kb_native_access a JOIN kb_sale_clock c ON c.org=a.org AND c.actor=a.uid
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role IN ('owner','admin','operator')),0) AS revision,
 count(*) AS bookings, coalesce(sum(phase='closed'),0) AS closed,
 coalesce(sum(150000*party),0) AS totalMinor,
 coalesce(sum(cash_minor),0) AS cashMinor,coalesce(sum(online_minor),0) AS onlineMinor,
 coalesce(sum(cash_due),0) AS dueMinor,
 coalesce(sum(CASE WHEN direct THEN party*(CASE mode WHEN 'manual' THEN 100000 ELSE 79000 END) ELSE 0 END),0) AS directMinor,
 coalesce(sum(CASE WHEN settled THEN party*(CASE mode WHEN 'hybrid' THEN 21000 ELSE 100000 END) ELSE 0 END),0) AS platformMinor,
 coalesce(sum(CASE WHEN settled THEN party*(CASE mode WHEN 'hybrid' THEN 210 ELSE 1000 END) ELSE 0 END),0) AS feeMinor
FROM (
 SELECT s.*,
 EXISTS(SELECT 1 FROM kb_active_sandbox_event e WHERE e.org=s.org AND e.sale=s.id AND e.action='direct') AS direct,
 EXISTS(SELECT 1 FROM kb_active_sandbox_event e WHERE e.org=s.org AND e.sale=s.id AND e.action='reconcile') AS settled
 FROM kb_native_access a JOIN kb_active_sandbox_summary s ON s.org=a.org AND s.actor=a.uid
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role IN ('owner','admin','operator') AND s.state='reserved'
)
