WITH a AS MATERIALIZED (SELECT uid,role FROM kb_fin_permitted WHERE hash=?1 AND device=?2 AND org=?3),
 balances AS (SELECT account,sum(delta) balance FROM kb_fin_movement WHERE org=?3 GROUP BY account),
 accounts(id) AS (
 SELECT uid FROM a UNION SELECT 'bank' FROM a WHERE role='owner'
 UNION SELECT account FROM balances WHERE EXISTS(SELECT 1 FROM a WHERE role='owner'))
SELECT k.id,coalesce(b.balance,0) balanceMinor,
 coalesce((SELECT sum(p.amount) FROM kb_fin_pending p WHERE p.org=?3 AND p.kind='handover' AND p.source=k.id),0)
 +coalesce((SELECT h.held FROM kb_pay_held h WHERE h.org=?3 AND h.account=k.id),0) pendingMinor,
 (b.account IS NULL AND EXISTS(SELECT 1 FROM a WHERE role='owner' AND k.id IN (uid,'bank'))) canOpen,
 (coalesce(b.balance,0)>0 AND EXISTS(SELECT 1 FROM a WHERE role='owner' AND k.id NOT IN (uid,'bank'))
   AND NOT EXISTS (SELECT 1 FROM kb_fin_permitted_members m WHERE m.org=?3 AND m.uid=k.id
    AND (m.role IN ('owner','admin','operator') OR m.cashier=1))) canRecover
 FROM accounts k LEFT JOIN balances b ON b.account=k.id ORDER BY k.id
