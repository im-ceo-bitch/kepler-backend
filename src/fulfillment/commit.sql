INSERT INTO kb_fulfillment_event(org,departure,revision,id,actor,action,fingerprint,payload)
 SELECT a.org,d.departure,d.decision+1,?5,a.uid,?6,?7,?8
 FROM kb_supplier_actor a JOIN kb_fulfillment_trip d ON d.org=a.org
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND d.departure=?4 AND a.role='owner' AND d.valid
 AND d.phase='planned' AND d.currency='USD' AND a.uid=json_extract(?8,'$.uid')
 AND d.decision=json_extract(?8,'$.decision') AND d.plan=json_extract(?8,'$.plan')
 AND d.book=json_extract(?8,'$.book') AND d.changes=json_extract(?8,'$.changes')
 AND coalesce((SELECT max(seq) FROM kb_supply_log WHERE agency=d.org),0)=json_extract(?8,'$.serial')
 AND (?6<>'limit' OR json_extract(?8,'$.limitMinor') BETWEEN 0 AND d.budgetMinor)
 AND (?6='limit' OR (a.verified=1 AND EXISTS(SELECT 1 FROM kb_payout_sandbox k
    WHERE k.org=d.org AND k.tenant=json_extract(?8,'$.tenant') AND k.enabled=1)))
 AND (?6='limit' OR NOT EXISTS(SELECT 1 FROM json_each(?8,'$.orders') j
   LEFT JOIN kb_fulfillment_line s ON s.org=d.org AND s.departure=d.departure AND s.id=j.value->>'id'
   LEFT JOIN kb_fulfillment_service w ON w.org=d.org AND w.departure=d.departure AND w.group_id=s.group_id AND w.component=s.component
   WHERE s.id IS NULL OR s.verified<>1 OR w.assignee IS NULL OR s.currency<>'USD'
    OR NOT EXISTS(SELECT 1 FROM kb_pilot_access g WHERE g.agency=d.org AND g.supplier=s.supplier
       AND g.departure=d.departure AND g.component=s.component)
    OR s.status NOT IN ('held','quoted') OR s.revision<>j.value->>'revision' OR s.expires<=unixepoch()
    OR s.token IS NOT j.value->>'token' OR s.totalMinor IS NOT j.value->>'amount'
    OR (s.paymentAt<=unixepoch()) IS NOT (j.value->>'due') OR w.dueDay<(unixepoch()+10800)/86400
    OR (?6='run' AND NOT s.approved AND (s.totalMinor>s.initialMinor OR s.cancelAt<=unixepoch() OR s.commitmentMinor>s.totalMinor))))
 ON CONFLICT DO NOTHING RETURNING revision
