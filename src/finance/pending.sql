SELECT e.seq,e.id,e.actor,e.kind,e.created,e.remaining amountMinor,e.sale saleID,e.group_id groupID,
 e.source,e.target,e.ref reference,e.note,CASE WHEN e.kind='invoice' THEN e.amount END expectedMinor
 FROM kb_fin_permitted a JOIN kb_fin_pending e ON e.org=a.org
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND (?4='' OR e.sale=?4) AND (?5='' OR e.group_id=?5)
 AND (a.role='owner' OR (e.kind='handover' AND a.uid IN (e.actor,e.target))
      OR (e.kind='request' AND e.actor=a.uid AND a.role IN ('operator','admin'))
      OR (e.kind='request' AND a.cashier=1 AND a.mode IN ('cashier','hybrid')))
 ORDER BY e.seq LIMIT 51 OFFSET CAST(?6 AS INTEGER)
