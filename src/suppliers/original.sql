SELECT c.id,c.org,c.partner,c.document,json_extract(l.payload,'$.pdfSHA256') digest
 FROM kb_supplier_log l JOIN kb_staff_supplier a ON a.org IN (l.agency,l.supplier)
 JOIN kb_partner_contract c ON c.org=l.agency AND c.id=json_extract(l.payload,'$.importID')
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND l.agreement=?4
 AND l.version=CAST(?5 AS INTEGER) AND l.action='import'
