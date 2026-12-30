SELECT d.*,a.uid,
 coalesce((SELECT sum(max(0,iif(x.paymentAt<=unixepoch(),x.totalMinor,x.depositMinor)-x.paidMinor-x.heldMinor)
   +iif(x.paidMinor+x.heldMinor<iif(x.paymentAt<=unixepoch(),x.totalMinor,x.depositMinor),max(0,coalesce(x.feeCap,0)-x.charged),0))
   FROM kb_fulfillment_line x WHERE x.org=d.org AND x.departure<>d.departure AND x.currency='USD'
    AND x.status IN ('pending','confirmed','cancelPending')),0) otherDue,a.verified,unixepoch() AS now,
 coalesce((SELECT units-held FROM kb_pay_pocket WHERE org=d.org AND account='bank'
     AND currency='USD' AND units=book AND held=held_book),0) bankMinor,
 (SELECT tenant FROM kb_payout_sandbox WHERE org=d.org AND enabled=1) tenant,
 coalesce((SELECT max(seq) FROM kb_supply_log WHERE agency=d.org),0) serial,
 EXISTS(SELECT 1 FROM kb_fulfillment_gate g WHERE g.org=d.org AND g.departure=d.departure AND g.ready) ready
 FROM kb_supplier_actor a JOIN kb_fulfillment_trip d ON d.org=a.org
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND d.departure=?4 AND a.role='owner'
