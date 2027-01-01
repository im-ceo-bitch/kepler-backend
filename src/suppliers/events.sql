SELECT e.id,e.actor,e.org,e.action,e.created,e.revision,e.version,e.payload,e.fingerprint
 FROM kb_supplier_log e JOIN kb_staff_supplier a ON a.org IN (e.agency,e.supplier)
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND e.agreement=?4 ORDER BY e.revision
