SELECT s.id,s.group_id groupID,coalesce((SELECT phase FROM kb_departure_stage z
 WHERE z.org=?3 AND z.departure=s.group_id),'planned') phase,s.actor,s.title,s.start_day startDay,s.party,s.total totalMinor,
 s.paid paidMinor,s.total-s.paid dueMinor,s.request_id requestID,
 (SELECT e.amount FROM kb_fin_event e WHERE e.org=s.org AND e.id=s.request_id) requestedMinor
 FROM kb_fin_permitted a JOIN kb_collection_balance s ON s.org=a.org
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND (?4='' OR s.id=?4) AND (?5='' OR s.group_id=?5)
 AND (a.role='owner' OR (a.role IN ('operator','admin') AND s.actor=a.uid)
      OR (a.cashier=1 AND a.mode IN ('cashier','hybrid') AND s.request_id IS NOT NULL))
 ORDER BY s.request_id IS NOT NULL DESC,s.start_day DESC,s.id LIMIT 51 OFFSET CAST(?6 AS INTEGER)
