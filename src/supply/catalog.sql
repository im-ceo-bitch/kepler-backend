-- A private calendar is visible only to the holder of a matching, active
-- bilateral agreement. Public results never disclose the other buyer's rate.
SELECT CASE WHEN a.org=l.supplier OR json_extract(l.data,'$.contractIDs') IS NULL THEN l.data
 ELSE json_set(l.data,'$.contractIDs',json((
    SELECT json_group_array(x.value) FROM json_each(l.data,'$.contractIDs') x
    WHERE EXISTS(SELECT 1 FROM kb_supplier_log i WHERE i.agreement=x.value AND i.revision=1 AND i.agency=?3)
  ))) END AS data
FROM kb_staff_supplier a
JOIN kb_supplier_company b ON b.id=a.org
JOIN kb_supply_stock l JOIN kb_supplier_company v ON v.id=l.supplier
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND (
 l.supplier=a.org OR (
  v.verified=1 AND v.enabled=1 AND b.owner<>v.owner
  AND json_extract(l.data,'$.supplierName')=v.name AND json_extract(l.data,'$.archived')=0
  AND json_extract(l.data,'$.endDay')>=(unixepoch()+10800)/86400
  AND (json_extract(l.data,'$.published')=1 OR EXISTS(
    SELECT 1 FROM kb_supplier_rates r WHERE r.org=?3 AND r.supplierOrg=l.supplier
     AND (json_extract(l.data,'$.contractIDs') IS NULL OR EXISTS(
          SELECT 1 FROM json_each(l.data,'$.contractIDs') x WHERE x.value=r.id))
     AND r.startDay<=json_extract(l.data,'$.endDay') AND r.endDay>=json_extract(l.data,'$.startDay')
     AND r.component=json_extract(l.data,'$.component') AND r.unit=json_extract(l.data,'$.unit')
     AND r.currency=json_extract(l.data,'$.currency') AND r.endDay>=(unixepoch()+10800)/86400
  ))))
ORDER BY (l.supplier=?3) DESC,l.seq DESC LIMIT 101 OFFSET CAST(?4 AS INTEGER)
