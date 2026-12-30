-- Internal, read-only, aggregate operations snapshot. No per-person fields.
WITH jobs AS (
 SELECT state,due,changed FROM kb_connect_job WHERE state IN ('pending','sending','unknown','blocked')
 UNION ALL SELECT state,due,changed FROM kb_messenger_job WHERE state IN ('pending','sending','unknown','blocked')
)
SELECT unixepoch() AS observed_at,
 (SELECT count(*) FROM kb_scan_lease WHERE expires<=unixepoch()) AS expired_scan_leases,
 (SELECT count(*) FROM kb_active_pdf p WHERE NOT EXISTS(
    SELECT 1 FROM kb_scan_lease l WHERE l.org=p.org AND l.sale=p.sale AND l.slot=p.slot)) AS scans_without_lease,
 (SELECT count(*) FROM jobs WHERE state='unknown') AS uncertain_deliveries,
 (SELECT count(*) FROM jobs WHERE state='blocked') AS blocked_deliveries,
 (SELECT count(*) FROM jobs WHERE (state='pending' AND due<unixepoch()-900)
    OR (state='sending' AND changed<unixepoch()-900)) AS delayed_deliveries,
 (SELECT count(*) FROM kb_collection_unresolved) AS open_collections,
 (SELECT count(*) FROM kb_pilot_scope WHERE revoked=0 AND approved_at<=unixepoch()
    AND enabled_until>unixepoch() AND enabled_until<=unixepoch()+86400) AS approvals_due_24h;
