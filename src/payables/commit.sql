-- Verify the clock, lease, order revisions and departure under one writer lock.
WITH c AS (
 SELECT json_extract(?4,'$.kind') kind,json_extract(?4,'$.data.id') entity,
  json_extract(?4,'$.account') account,json_extract(?4,'$.amount') amount,
  json_extract(?4,'$.fee') fee,json_extract(?4,'$.bankRef') bank_ref,
  json_extract(?4,'$.data') data,json_extract(?4,'$.revision') seen,
  json_extract(?4,'$.tenant') tenant,json_extract(?4,'$.id') cmd
)
INSERT INTO kb_pay_event(org,actor,id,revision,fingerprint,entity,kind,account,amount,fee,bank_ref,data)
 SELECT a.org,a.uid,c.cmd,c.seen+1,?5,c.entity,c.kind,c.account,c.amount,c.fee,c.bank_ref,c.data
 FROM c CROSS JOIN kb_supplier_actor a
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role='owner'
 AND EXISTS(SELECT 1 FROM kb_fin_access f WHERE f.hash=?1 AND f.device=?2 AND f.org=?3 AND f.uid=a.uid AND f.role='owner')
 AND c.seen=coalesce((SELECT max(revision) FROM kb_pay_event WHERE org=?3),0)
 AND NOT EXISTS(SELECT 1 FROM kb_fin_event WHERE org=?3 AND id=c.cmd)
 AND NOT EXISTS(SELECT 1 FROM kb_cash_audit WHERE org=?3 AND id=c.cmd)
 AND (c.bank_ref IS NULL OR NOT EXISTS(SELECT 1 FROM kb_cash_book WHERE org=?3 AND bank_ref=c.bank_ref))
 AND (json_extract(c.data,'$.channel')='manual' OR EXISTS(
   SELECT 1 FROM kb_payout_sandbox k JOIN kb_supplier_company z ON z.id=json_extract(c.data,'$.supplier')
   WHERE k.org=a.org AND k.enabled=1 AND k.tenant=c.tenant AND a.verified=1 AND z.verified=1
    AND z.enabled=1 AND z.owner<>a.uid AND z.name=json_extract(c.data,'$._supplierName')))
 AND NOT EXISTS(SELECT 1 FROM json_each(?4,'$.witness') w
   LEFT JOIN kb_supply_order s ON s.agency=a.org AND s.id=w.key
   LEFT JOIN kb_departure_ops b ON b.org=a.org AND b.departure=s.departure
   LEFT JOIN kb_departure_stage d ON d.org=a.org AND d.departure=s.departure
   WHERE s.seq IS NOT json_extract(w.value,'$[0]') OR b.revision IS NOT json_extract(w.value,'$[1]') OR d.phase='closed')
 AND (c.kind<>'invoice' OR NOT EXISTS(SELECT 1 FROM json_each(c.data,'$.orderIDs') j JOIN kb_pay_billed x
   ON x.org=a.org AND x.order_id=j.value))
 AND (c.kind<>'hold' OR (c.account='bank' AND EXISTS(
   SELECT 1 FROM kb_pay_pocket p WHERE p.org=a.org AND p.account=c.account AND p.currency='USD'
    AND p.units=p.book AND p.held=p.held_book AND p.units-p.held>=c.amount+c.fee)))
 AND CASE
   WHEN c.kind IN ('invoice','hold') OR (c.kind='pay' AND json_extract(c.data,'$.channel')='manual')
    THEN c.entity=c.cmd AND NOT EXISTS(SELECT 1 FROM kb_pay_event q WHERE q.org=a.org AND q.entity=c.entity)
   ELSE EXISTS(SELECT 1 FROM kb_pay_latest q WHERE q.org=a.org AND q.entity=c.entity
    AND json_extract(q.data,'$.supplier')=json_extract(c.data,'$.supplier')
    AND json_extract(q.data,'$.channel')=json_extract(c.data,'$.channel')
    AND CASE c.kind
     WHEN 'defer' THEN q.kind IN ('invoice','defer') AND json_extract(q.data,'$.orderIDs')=json_extract(c.data,'$.orderIDs')
     WHEN 'reserve' THEN q.kind='hold' AND json_extract(c.data,'$.status')='reserved'
     WHEN 'pay' THEN q.kind='reserve' AND json_extract(q.data,'$.amountMinor')=c.amount
      AND json_extract(q.data,'$.feeMinor')=c.fee AND json_extract(c.data,'$.status')='paid'
     ELSE json_extract(q.data,'$.status')='paid' AND json_extract(c.data,'$.status')='paid' END) END
 ON CONFLICT DO NOTHING RETURNING revision
