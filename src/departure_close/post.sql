-- The Worker first evaluates readiness against the exact source witness.
-- Any other commit, midnight, owner transfer or revoked grant invalidates it.
INSERT INTO kb_close_event(org,departure,revision,id,actor,action,phase,note,amount,reference,
  fingerprint,paid,expense,profit)
-- Storage keeps the original immutable action vocabulary. The destination
-- phase distinguishes a pre-departure correction from reopening the ledger.
SELECT a.org,a.id,a.revision+1,?6,a.uid,iif(?7='regroup','reopen',?7),
 CASE ?7 WHEN 'regroup' THEN 'planned' WHEN 'gather' THEN 'gathering' WHEN 'depart' THEN 'departed' WHEN 'return' THEN 'returned'
  WHEN 'close' THEN 'closed' WHEN 'reopen' THEN 'returned' ELSE a.phase END,
 ?8,CAST(nullif(?9,'') AS INTEGER),nullif(?10,''),?11,
 CAST(nullif(?12,'') AS INTEGER),CAST(nullif(?13,'') AS INTEGER),CAST(nullif(?14,'') AS INTEGER)
FROM a
WHERE a.witness=?5 AND a.bookRevision IS NOT NULL
 AND (a.mode='manual' OR (a.mode='hybrid' AND a.mixedRoutes) OR (a.mode='iumrah' AND a.managedRoutes))
 AND (a.mode<>'iumrah' OR ?7 NOT IN ('gather','depart') OR (a.managedReady=1 AND a.tasksFinished=1))
 AND NOT EXISTS(SELECT 1 FROM kb_close_event x WHERE x.org=a.org AND x.id=?6)
 AND (
  (?7='gather' AND a.phase='planned' AND a.stale=0 AND (a.mode='manual' OR a.tasksFinished))
  OR (?7='depart' AND a.phase='gathering' AND a.stale=0 AND a.today>=a.startDay)
  OR (?7='return' AND a.phase='departed' AND a.today>=a.endDay)
  OR (a.owner=1 AND (
     (?7='close' AND a.phase='returned' AND a.stale=0
       AND EXISTS(SELECT 1 FROM kb_collection_balance s WHERE s.org=a.org AND s.group_id=a.id)
       AND NOT EXISTS(SELECT 1 FROM kb_collection_balance s WHERE s.org=a.org AND s.group_id=a.id AND s.total<>s.paid)
       AND NOT EXISTS(SELECT 1 FROM kb_fin_pending p WHERE p.org=a.org AND p.group_id=a.id)
       AND NOT EXISTS(SELECT 1 FROM kb_pay_open_checks h WHERE h.org=a.org AND h.departure=a.id)
       AND NOT EXISTS(SELECT 1 FROM kb_pay_departure p WHERE p.org=a.org AND p.departure=a.id
          AND (p.openCount>0 OR p.outstanding<>0))
       AND NOT EXISTS(SELECT 1 FROM kb_close_issue i WHERE i.org=a.org AND i.departure=a.id)
       AND NOT EXISTS(SELECT 1 FROM kb_active_sale s LEFT JOIN kb_sale_portal_state p ON p.org=s.org AND p.sale=s.id
           WHERE s.org=a.org AND s.group_id=a.id AND s.state='reserved' AND (p.ready IS NOT 1 OR p.reconciled IS NOT 1))
       AND CAST(?12 AS INTEGER)=(SELECT coalesce(sum(paid),0) FROM kb_collection_balance s WHERE s.org=a.org AND s.group_id=a.id)
       AND CAST(?13 AS INTEGER)=(SELECT coalesce(sum(amount),0) FROM kb_fin_event e WHERE e.org=a.org AND e.group_id=a.id
            AND e.kind IN ('expense','settle'))
         +coalesce((SELECT p.cost+p.fees-p.refunds FROM kb_pay_departure p
            WHERE p.org=a.org AND p.departure=a.id),0)
     )
     OR (?7='reopen' AND a.phase='closed')
     OR (?7='regroup' AND a.mode='iumrah' AND a.phase='gathering')
     OR (a.phase<>'closed' AND ?7 IN ('refundDue','dispute') AND
         (?10='' OR EXISTS(SELECT 1 FROM kb_collection_balance s WHERE s.org=a.org AND s.group_id=a.id AND s.id=?10)))
     OR (a.phase<>'closed' AND ?7='resolve' AND EXISTS(
         SELECT 1 FROM kb_close_issue x WHERE x.org=a.org AND x.departure=a.id AND x.id=?10))
   ))
 )
RETURNING revision
