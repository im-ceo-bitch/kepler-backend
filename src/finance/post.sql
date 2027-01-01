-- One guarded write. The receipt lookup in the same D1 batch also answers retries.
WITH actor AS (
 SELECT *,role='owner' boss,role IN ('admin','operator') seller,
   cashier=1 AND mode IN ('cashier','hybrid') teller
 FROM kb_fin_permitted WHERE hash=?1 AND device=?2 AND org=?3 AND revision=CAST(?4 AS INTEGER)
), cmd AS (
 SELECT ?5 id,?6 kind,CAST(?7 AS INTEGER) amount,NULLIF(?8,'') sale,NULLIF(?9,'') gid,
  NULLIF(?10,'') ref,NULLIF(?11,'') target,NULLIF(?12,'') source,?13 note,?14 fingerprint
), facts AS (
 SELECT a.*,c.*,s.actor seller_id,s.total,s.paid,s.request_id,s.group_id sale_group,
  p.kind parent,p.target recipient,p.actor sender,p.amount original,p.remaining,p.group_id parent_group,p.sale parent_sale,
  m.role target_role,m.cashier target_cashier,m.witness,
  coalesce((SELECT sum(delta) FROM kb_fin_movement v WHERE v.org=?3 AND v.account=coalesce(c.source,a.uid)),0) balance,
  coalesce((SELECT sum(q.amount) FROM kb_fin_pending q WHERE q.org=a.org AND q.kind='handover' AND q.source=coalesce(c.source,a.uid)),0)
    +coalesce((SELECT h.held FROM kb_pay_held h WHERE h.org=a.org AND h.account=coalesce(c.source,a.uid)),0) held
 FROM actor a CROSS JOIN cmd c
 LEFT JOIN kb_collection_balance s ON s.org=a.org AND s.id=c.sale
 LEFT JOIN kb_fin_pending p ON p.org=a.org AND p.id=c.ref
 LEFT JOIN kb_fin_permitted_members m ON m.org=?3 AND m.uid=c.target
)
INSERT INTO kb_fin_event(org,id,actor,kind,amount,sale,group_id,source,target,ref,expected,note,witness,fingerprint)
 SELECT org,id,uid,kind,CASE WHEN kind='accept' THEN original ELSE amount END,
  coalesce(sale,parent_sale),coalesce(sale_group,parent_group,gid),
  CASE WHEN kind='accept' THEN sender WHEN kind IN ('handover','deposit','count') THEN uid ELSE source END,
  CASE WHEN kind IN ('accept','collect','recoverCash') THEN uid WHEN kind IN ('bankReceipt','deposit') THEN 'bank' ELSE target END,
  ref,CASE WHEN kind='count' THEN balance END,note,CASE WHEN kind IN ('grant','revoke') THEN witness END,fingerprint
 FROM facts
 WHERE NOT EXISTS(SELECT 1 FROM kb_fin_event e WHERE e.org=facts.org AND e.id=facts.id)
 AND (gid IS NULL OR EXISTS(SELECT 1 FROM kb_planning g WHERE g.org=facts.org AND g.id=gid AND g.kind='departure'))
 AND CASE kind
  WHEN 'policy' THEN boss AND target IN ('owner','managers','cashier','hybrid')
  WHEN 'grant' THEN boss AND target<>uid AND target_role IS NOT NULL AND target_cashier=0
  WHEN 'revoke' THEN boss AND target<>uid AND target_cashier=1
  WHEN 'request' THEN (boss OR (seller AND seller_id=uid)) AND request_id IS NULL AND amount<=total-paid
  WHEN 'collect' THEN amount<=total-paid AND (
    (ref IS NULL AND request_id IS NULL AND (boss OR (seller AND seller_id=uid AND mode IN ('managers','hybrid'))))
    OR (ref=request_id AND parent='request' AND sale=parent_sale AND amount=original AND (boss OR teller)))
  WHEN 'bankReceipt' THEN boss AND request_id IS NULL AND amount<=total-paid
  WHEN 'refund' THEN boss AND request_id IS NULL AND amount<=paid AND source IN (uid,'bank') AND amount<=balance-held
  WHEN 'recoverCash' THEN boss AND source NOT IN (uid,'bank') AND amount<=balance-held AND length(trim(note))>0
   AND NOT EXISTS (SELECT 1 FROM kb_fin_permitted_members m WHERE m.org=?3 AND m.uid=facts.source
    AND (m.role IN ('owner','admin','operator') OR m.cashier=1))
  WHEN 'handover' THEN target<>uid AND (target_role='owner' OR target_cashier=1) AND amount<=balance-held
  WHEN 'accept' THEN parent='handover' AND uid=recipient AND (boss OR cashier=1)
  WHEN 'cancel' THEN (parent='handover' AND (boss OR sender=uid OR recipient=uid))
   OR (parent='request' AND (boss OR (seller AND sender=uid))) OR (parent='invoice' AND boss AND original=remaining)
  WHEN 'deposit' THEN boss AND amount<=balance-held
  WHEN 'expense' THEN boss AND source IN (uid,'bank') AND amount<=balance-held
  WHEN 'invoice' THEN boss
  WHEN 'settle' THEN boss AND parent='invoice' AND amount<=remaining AND source IN (uid,'bank') AND amount<=balance-held
  WHEN 'count' THEN amount=balance OR length(trim(note))>0
  WHEN 'opening' THEN boss AND target IN (uid,'bank') AND NOT EXISTS(
   SELECT 1 FROM kb_fin_movement v WHERE v.org=?3 AND v.account=facts.target)
  ELSE 0 END
 ON CONFLICT(org,id) DO NOTHING
