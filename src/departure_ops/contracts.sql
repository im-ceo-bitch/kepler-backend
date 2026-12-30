-- The list is intentionally narrow. No proposal text, signed originals,
-- signing keys, contact data or pending negotiations are disclosed here.
SELECT c.id,c.revision,c.number,c.partnerID,c.partnerName,c.partnerRevision,
       c.component,c.kind,c.unit,c.startDay,c.endDay,c.currency,c.tariffMinor,
       c.releaseDays,c.paymentDays,c.quota,c.editionDigest,c.supplierOrg,c.importID
FROM kb_departure_actor a JOIN kb_departure_rate c ON c.org=a.org
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.manager=1
  AND c.startDay<=CAST(?5 AS INTEGER) AND c.endDay>=CAST(?4 AS INTEGER)
ORDER BY c.editionDigest IS NOT NULL DESC,c.partnerName,c.number,c.id LIMIT 1001
