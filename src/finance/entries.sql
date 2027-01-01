SELECT e.seq,e.id,e.actor,
 CASE WHEN e.witness='iu9' THEN iif(e.kind='expense','supplierPayment','supplierRefund') ELSE e.kind END AS kind,e.created,e.amount amountMinor,e.sale saleID,e.group_id groupID,
 e.source,e.target,e.ref reference,e.expected expectedMinor,
 CASE WHEN a.role='owner' OR e.actor=a.uid OR e.kind IN ('handover','accept') THEN e.note ELSE '' END note,e.seq position,0 tie
 FROM kb_fin_permitted a JOIN kb_fin_event e ON e.org=a.org
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND (?4='' OR e.sale=?4) AND (?5='' OR e.group_id=?5)
 AND (a.role='owner' OR e.actor=a.uid OR (e.kind IN ('handover','accept') AND a.uid IN (e.source,e.target))
      OR (e.sale IS NOT NULL AND a.role IN ('operator','admin') AND EXISTS(
        SELECT 1 FROM kb_active_sale s WHERE s.org=e.org AND s.id=e.sale AND s.actor=a.uid)))
 UNION ALL
 SELECT r.ordinal,r.id,r.actor,'bankCheck',r.changed,r.actual,NULL,NULL,'bank',NULL,NULL,r.expected,r.note,r.at_seq,r.ordinal
 FROM kb_fin_permitted a JOIN kb_cash_audit r ON r.org=a.org AND r.account='bank'
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role='owner' AND ?4='' AND ?5=''
 ORDER BY position DESC,tie DESC LIMIT 51 OFFSET CAST(?6 AS INTEGER)
