SELECT k.id,k.org,k.partner,k.document,k.number,k.kind,k.start_day startDay,k.end_day endDay,
 k.tariff_minor tariffMinor,k.currency,k.payment_days paymentDays,k.release_days releaseDays,k.unit,k.quota
 FROM kb_supplier_actor a JOIN kb_partner_contract k ON a.org=k.org
 JOIN kb_partner p ON p.org=k.org AND p.id=k.partner
 JOIN kb_supplier_head h ON h.agency=a.org AND h.agreement=?4
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role='owner' AND k.id=?5
 AND k.revision=CAST(?6 AS INTEGER) AND p.kind=json_extract(h.invite,'$.component') AND k.archived=0 AND p.archived=0
