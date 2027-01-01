-- ?4 is the complete next order calculated by the Worker. The client can
-- supply neither status nor capacity. Every mutable dependency of a quote
-- is checked again below under SQLite's writer lock. A zero-row result is
-- a conflict unless the same command was already committed.
WITH c AS (
 SELECT json_extract(?4,'$.id') id,json_extract(?4,'$.revision') rev,
  json_extract(?4,'$.agency') buyer,json_extract(?4,'$.supplier') seller,
  json_extract(?4,'$.spec.departure') dep,json_extract(?4,'$.spec.groupID') grp,
  json_extract(?4,'$.spec.component') component,json_extract(?4,'$.spec.source') source,
  json_extract(?4,'$.spec.quantity') qty,
  json_extract(?4,'$.spec.startDay') firstDay,json_extract(?4,'$.spec.endDay') lastDay,
  json_extract(?4,'$.spec.listingID') stock,json_extract(?4,'$.spec.contractID') rate,
  json_extract(?4,'$.spec.listingRevision') stockRev,json_extract(?4,'$.spec.contractRevision') rateRev,
  json_extract(?4,'$.quotaBound') bounded,json_extract(?4,'$.rootContract') root,
  json_extract(?4,'$.negotiated') negotiated,json_extract(?4,'$.status') state,
  json_extract(?4,'$.expires') deadline,json_extract(?4,'$.quote.releaseAt') releaseAt,
  json_extract(?5,'$.id') cmd,json_extract(?5,'$.action') op
)
INSERT INTO kb_supply_log(id,revision,org,actor,command,action,fingerprint,agency,supplier,
 departure,group_id,listing,contract,quantity,status,expires,data)
SELECT c.id,c.rev,a.org,a.uid,c.cmd,c.op,?6,c.buyer,c.seller,c.dep,c.grp,c.stock,
       iif(c.bounded=1 AND c.negotiated=0,c.root,NULL),c.qty,c.state,c.deadline,?4
FROM c CROSS JOIN kb_staff_supplier a
JOIN kb_supplier_company b ON b.id=c.buyer
LEFT JOIN kb_supply_order o ON o.id=c.id
LEFT JOIN kb_supply_stock l ON l.id=c.stock
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3
 AND (c.seller IS NULL OR c.op IN ('cancel','approveCancel','refuseCancel','reject')
   OR EXISTS(SELECT 1 FROM kb_pilot_access g WHERE g.agency=c.buyer AND g.supplier=c.seller
      AND g.departure=c.dep AND g.component=c.component))
 AND a.org IN (c.buyer,c.seller) AND c.rev=coalesce(o.revision,0)+1 AND c.rev BETWEEN 1 AND 64
 AND (c.stock IS NULL)=(c.seller IS NULL) AND c.buyer IS NOT c.seller
 AND NOT EXISTS(SELECT 1 FROM kb_departure_stage x
   WHERE x.org=c.buyer AND x.departure=c.dep AND x.phase='closed')
 AND NOT EXISTS(SELECT 1 FROM kb_supply_log k WHERE k.id=c.id AND k.actor=a.uid AND k.org<>a.org)
 AND c.qty BETWEEN 1 AND 1000 AND c.lastDay BETWEEN c.firstDay AND c.firstDay+30
 AND (c.component<>'flight' OR c.lastDay=c.firstDay)
 AND json_array_length(?4,'$.quote.days')=c.lastDay-c.firstDay+1
 AND NOT EXISTS(SELECT 1 FROM json_each(?4,'$.quote.days') d
     WHERE json_extract(d.value,'$.day') IS NOT c.firstDay+d.key)
 -- Existing reservations carry their frozen scope, amount and bucket.
 -- Only an explicitly requested supplier quote may refresh the listing.
 AND (o.id IS NULL OR (o.agency=c.buyer AND o.supplier IS c.seller
   AND o.departure=c.dep AND o.group_id=c.grp AND o.quantity=c.qty AND o.listing IS c.stock
   AND json_extract(o.data,'$.spec.startDay')=c.firstDay AND json_extract(o.data,'$.spec.endDay')=c.lastDay
   AND json_extract(o.data,'$.spec.contractID') IS c.rate AND json_extract(o.data,'$.spec.contractRevision') IS c.rateRev
   AND json_extract(o.data,'$.spec.source')=c.source AND json_extract(o.data,'$.spec.component')=c.component
   AND (c.op='quote' OR (
     json_extract(o.data,'$.spec.listingRevision') IS c.stockRev
     AND o.contract IS iif(c.bounded=1 AND c.negotiated=0,c.root,NULL)
     AND json_extract(o.data,'$.quote.totalMinor') IS json_extract(?4,'$.quote.totalMinor')
     AND json_extract(o.data,'$.quote.cancelAt') IS json_extract(?4,'$.quote.cancelAt')
     AND json_extract(o.data,'$.quote.token') IS json_extract(?4,'$.quote.token')))))
 AND CASE c.op
  WHEN 'hold' THEN o.id IS NULL AND c.id=c.cmd AND c.state='held' AND c.seller IS NOT NULL AND a.org=c.buyer
  WHEN 'request' THEN o.id IS NULL AND c.id=c.cmd AND c.state='requested' AND c.seller IS NOT NULL AND a.org=c.buyer
  WHEN 'record' THEN o.id IS NULL AND c.id=c.cmd AND c.state='recorded' AND c.seller IS NULL AND a.org=c.buyer
     AND length(trim(json_extract(?4,'$.reference'))) BETWEEN 1 AND 120
  WHEN 'quote' THEN o.status='requested' AND c.state='quoted' AND a.org=c.seller
  WHEN 'submit' THEN o.status IN ('held','quoted') AND c.state='pending' AND a.org=c.buyer AND c.deadline=o.expires
  WHEN 'confirm' THEN o.status='pending' AND c.state='confirmed' AND a.org=c.seller
     AND length(trim(json_extract(?4,'$.reference'))) BETWEEN 1 AND 120
  WHEN 'reject' THEN o.status IN ('requested','pending') AND c.state='rejected' AND a.org=c.seller
  WHEN 'cancel' THEN a.org=c.buyer AND (
      (o.status IN ('held','requested','quoted','pending') AND c.state='cancelled')
      OR (unixepoch()<json_extract(o.data,'$.quote.cancelAt') AND (
       (o.status='confirmed' AND c.state='cancelPending' AND c.rev<64)
       OR (o.status='recorded' AND c.state='cancelled' AND length(trim(json_extract(?5,'$.reference'))) BETWEEN 1 AND 120))))
  WHEN 'approveCancel' THEN o.status='cancelPending' AND c.state='cancelled' AND a.org=c.seller
  WHEN 'refuseCancel' THEN o.status='cancelPending' AND c.state='confirmed' AND a.org=c.seller
     AND length(trim(json_extract(?5,'$.reference'))) BETWEEN 1 AND 120
  ELSE 0 END
 -- Unwinding an order must remain possible if verification later lapses.
 AND (c.op IN ('cancel','reject','approveCancel','refuseCancel') OR (
    (c.seller IS NULL OR (b.enabled=1 AND b.verified=1 AND EXISTS(
       SELECT 1 FROM kb_supplier_company s WHERE s.id=c.seller AND s.enabled=1 AND s.verified=1 AND s.owner<>b.owner
       AND s.name=json_extract(?4,'$.supplierName') AND b.name=json_extract(?4,'$.agencyName'))))
    AND EXISTS(SELECT 1 FROM kb_supply_departure p JOIN json_each(p.groups) g
      WHERE p.org=c.buyer AND p.departure=c.dep AND json_extract(g.value,'$.id')=c.grp
       AND c.firstDay>=p.startDay AND c.lastDay<=p.endDay AND (c.component<>'hotel' OR c.lastDay<p.endDay)
       AND (o.id IS NOT NULL OR (p.planRevision=json_extract(?5,'$.planRevision')
         AND p.bookRevision=json_extract(?5,'$.bookRevision'))))))
 -- Held quotes survive renegotiation. Only a new allocation, request or
 -- direct record needs current price authority, calendar and availability.
 AND (c.op NOT IN ('hold','record','request','quote') OR (
   c.firstDay>=(unixepoch()+10800)/86400
   AND c.negotiated=(c.op='quote')
   AND ((c.source='manual' AND c.rate IS NULL AND c.stock IS NULL)
     OR (c.source='catalog' AND c.rate IS NULL AND c.stock IS NOT NULL)
     OR (c.source='contract' AND c.rate IS NOT NULL))
   AND (c.rate IS NOT NULL OR c.bounded=0)
   AND (c.stock IS NULL OR (
     l.revision=c.stockRev AND l.supplier=c.seller AND json_extract(l.data,'$.archived')=0
     AND json_extract(l.data,'$.supplierName')=json_extract(?4,'$.supplierName')
     AND json_extract(l.data,'$.component')=c.component AND json_extract(l.data,'$.unit')=json_extract(?4,'$.quote.unit')
     AND json_extract(l.data,'$.currency')=json_extract(?4,'$.quote.currency')
     AND (json_extract(l.data,'$.published')=1 OR c.rate IS NOT NULL)
     AND (c.rate IS NULL OR json_extract(l.data,'$.contractIDs') IS NULL
          OR EXISTS(SELECT 1 FROM json_each(l.data,'$.contractIDs') allow WHERE allow.value=c.rate))
     AND c.firstDay>=json_extract(l.data,'$.startDay') AND c.lastDay<=json_extract(l.data,'$.endDay')
     AND c.deadline>unixepoch() AND (c.op='request' OR c.deadline<=c.releaseAt)
     AND c.deadline<=unixepoch()+iif(c.op='request',86400,60*json_extract(l.data,'$.holdMinutes'))
     AND c.deadline<=(c.firstDay+1-iif(c.op='hold',json_extract(l.data,'$.releaseDays'),0))*86400-10800
   ))
   AND (c.rate IS NULL OR EXISTS(
      SELECT 1 FROM kb_departure_rate r
      -- Bind directly so the agency and contract keys are pushed into
      -- both branches of the local and bilateral tariff view.
      WHERE r.org=json_extract(?4,'$.agency') AND r.id=json_extract(?4,'$.spec.contractID')
       AND r.revision=c.rateRev AND r.supplierOrg IS c.seller
       AND (r.component=c.component OR (r.component='other' AND c.seller IS NULL))
       AND r.unit=json_extract(?4,'$.quote.unit') AND r.currency=json_extract(?4,'$.quote.currency')
       AND c.firstDay>=r.startDay AND c.lastDay<=r.endDay
       AND (c.op='request' OR (c.op='quote' AND c.bounded=0)
         OR (r.kind='price' AND c.op='record' AND c.bounded=0)
         OR (r.kind IN ('quota','guarantee') AND c.op IN ('hold','record') AND c.bounded=1
           AND c.root=coalesce(r.importID,r.id)
           AND unixepoch()<(c.firstDay+1-iif(r.kind='quota',r.releaseDays,0))*86400-10800
           AND (c.op='record' OR c.deadline<=(c.firstDay+1-iif(r.kind='quota',r.releaseDays,0))*86400-10800)
           AND r.quota>=c.qty AND NOT EXISTS(
             SELECT 1 FROM kb_supply_use u WHERE u.agency=c.buyer AND u.contract=c.root
               AND u.day BETWEEN c.firstDay AND c.lastDay GROUP BY u.day HAVING sum(u.quantity)>r.quota-c.qty)
         ))
   ))
   -- Resolve physical stock from the saved calendar, never the preview.
   -- All concurrent allocations for this listing, including negotiated
   -- extras, spend from precisely the same nightly pool.
   AND (c.op NOT IN ('hold','quote') OR NOT EXISTS(
     SELECT 1 FROM json_each(?4,'$.quote.days') d
     WHERE c.qty+coalesce((SELECT sum(u.quantity) FROM kb_supply_use u
       WHERE u.listing=c.stock AND u.day=c.firstDay+d.key),0)
       >coalesce((SELECT json_extract(e.value,'$.capacity') FROM json_each(l.data,'$.exceptions') e
            WHERE c.firstDay+d.key BETWEEN json_extract(e.value,'$.startDay') AND json_extract(e.value,'$.endDay')),
            json_extract(l.data,'$.capacity'))
   ))
 ))
ON CONFLICT DO NOTHING RETURNING revision
