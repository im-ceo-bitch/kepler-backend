SELECT a.org,a.uid,unixepoch() AS now,
 coalesce((SELECT max(revision) FROM kb_pay_event WHERE org=a.org),0) revision,
 (SELECT tenant FROM kb_payout_sandbox WHERE org=a.org AND enabled=1) tenant,
 coalesce((SELECT units-held FROM kb_pay_pocket p WHERE p.org=a.org AND p.account='bank'
    AND currency='USD' AND units=book AND held=held_book),0) bankMinor,
 coalesce((SELECT units-held FROM kb_pay_pocket p WHERE p.org=a.org AND p.account=a.uid
    AND currency='USD' AND units=book AND held=held_book),0) cashMinor
 FROM kb_supplier_actor a JOIN kb_fin_access f ON f.hash=a.hash AND f.device=a.device AND f.org=a.org AND f.uid=a.uid
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role='owner' AND f.role='owner'
