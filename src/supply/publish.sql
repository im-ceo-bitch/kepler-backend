-- The editor can change calendars and prices but cannot replace the
-- underlying hotel room type / flight or invalidate an outstanding hold.
WITH product AS (
 SELECT json_extract(?4,'$.id') id,json_extract(?4,'$.revision') revision,
   json_extract(?4,'$.startDay') firstDay,json_extract(?4,'$.endDay') lastDay
)
INSERT INTO kb_supply_catalog(id,revision,supplier,actor,fingerprint,data)
 SELECT p.id,p.revision,a.org,a.uid,?5,?4
 FROM kb_supplier_actor a CROSS JOIN product p
 LEFT JOIN kb_supply_stock s ON s.id=p.id
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role='owner' AND a.verified=1
  AND json_extract(?4,'$.supplier')=a.org AND json_extract(?4,'$.supplierName')=a.name
  AND ((p.revision=1 AND s.id IS NULL) OR
    (s.supplier=a.org AND p.revision=s.revision+1
     AND json_extract(s.data,'$.code')=json_extract(?4,'$.code')
     AND json_extract(s.data,'$.component')=json_extract(?4,'$.component')
     AND json_extract(s.data,'$.unit')=json_extract(?4,'$.unit')
     AND json_extract(s.data,'$.currency')=json_extract(?4,'$.currency')))
  -- An owner may scope a rate to a particular room type or flight.
  -- An old inactive link may be retained for history; it cannot be sold.
  AND NOT EXISTS (
    SELECT 1 FROM json_each(?4,'$.contractIDs') link
    WHERE link.value IS NOT NULL AND NOT EXISTS(
      SELECT 1 FROM json_each(s.data,'$.contractIDs') prior WHERE prior.value=link.value
    ) AND NOT EXISTS (
      SELECT 1 FROM kb_supplier_rates r WHERE r.supplierOrg=a.org AND r.id=link.value
       AND r.component=json_extract(?4,'$.component') AND r.currency=json_extract(?4,'$.currency')
       AND r.unit=json_extract(?4,'$.unit') AND r.startDay<=p.lastDay AND r.endDay>=p.firstDay
       AND r.endDay>=(unixepoch()+10800)/86400
    ))
  AND NOT EXISTS (
    SELECT 1 FROM kb_supply_use u WHERE u.listing=p.id
      AND u.day>=(unixepoch()+10800)/86400
    GROUP BY u.day
    HAVING u.day NOT BETWEEN p.firstDay AND p.lastDay
      OR sum(u.quantity)>coalesce((
       SELECT json_extract(e.value,'$.capacity') FROM json_each(?4,'$.exceptions') e
       WHERE u.day BETWEEN json_extract(e.value,'$.startDay') AND json_extract(e.value,'$.endDay')
      ),json_extract(?4,'$.capacity')))
 ON CONFLICT DO NOTHING RETURNING revision
