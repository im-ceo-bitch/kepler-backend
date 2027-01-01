-- A newer version of a local price is never labelled as countersigned.
SELECT l.agreement,l.version,json_extract(l.payload,'$.importID') id,
 json_extract(l.payload,'$.importRevision') revision,
 EXISTS(SELECT 1 FROM kb_supplier_rates r WHERE r.org=l.agency AND r.id=l.agreement AND r.revision=l.version) confirmed
 FROM kb_supplier_log l JOIN kb_staff_supplier a ON a.org=l.agency
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND l.action='import'
