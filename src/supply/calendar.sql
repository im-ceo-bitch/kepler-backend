-- The supplier sees its totals, never the agency's other contracts or books.
SELECT json_extract(o.data,'$.spec.startDay')+d.key day,
 sum(iif(o.status IN ('held','pending','quoted'),o.quantity,0)) held,
 sum(iif(o.status IN ('confirmed','cancelPending'),o.quantity,0)) committed
FROM kb_supply_order o JOIN json_each(o.data,'$.quote.days') d
WHERE o.listing=?4 AND o.supplier=?3
 AND o.status IN ('held','pending','quoted','confirmed','cancelPending')
 AND EXISTS(SELECT 1 FROM kb_staff_supplier a WHERE a.hash=?1 AND a.device=?2 AND a.org=?3)
GROUP BY day ORDER BY day
