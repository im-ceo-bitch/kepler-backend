SELECT s.id,s.departure,coalesce(json_extract(p.payload,'$.name'),s.departure) departureName,
 coalesce(s.supplier,'local:'||coalesce(json_extract(s.data,'$.spec.contractID'),s.id)) supplier,
 json_extract(s.data,'$.supplierName') supplierName,
 json_extract(s.data,'$.quote.title') title,json_extract(s.data,'$.quote.currency') currency,
 json_extract(s.data,'$.spec.component') component,json_extract(s.data,'$.quote.depositMinor') depositMinor,
 json_extract(s.data,'$.quote.totalMinor') totalMinor,coalesce(json_extract(b.payload,'$.mode'),'manual') mode,
 s.seq AS _orderSeq,b.revision AS _book,s.status AS _status,
 coalesce(d.phase='closed',0) AS _closed,
 s.supplier IS NULL OR (sc.enabled=1 AND sc.verified=1 AND a.verified=1 AND sc.owner<>a.uid AND sc.name=json_extract(s.data,'$.supplierName')) AS _valid
 FROM kb_supplier_actor a JOIN kb_supply_order s ON s.agency=a.org
 JOIN kb_planning p ON p.org=s.agency AND p.id=s.departure AND p.kind='departure'
 JOIN kb_departure_ops b ON b.org=p.org AND b.departure=p.id
 LEFT JOIN kb_supplier_company sc ON sc.id=s.supplier
 LEFT JOIN kb_departure_stage d ON d.org=s.agency AND d.departure=s.departure
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role='owner'
 AND (s.status IN ('confirmed','recorded','cancelPending') OR
 (s.status='cancelled' AND EXISTS(SELECT 1 FROM kb_pay_billed i WHERE i.org=a.org AND i.order_id=s.id)))
 ORDER BY s.seq DESC LIMIT 2001
