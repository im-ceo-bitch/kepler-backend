SELECT j.*, b.reductionMinor,b.total-b.paid AS net_due FROM kb_connect_live_job j
JOIN kb_collection_balance b ON b.org=j.org AND b.id=j.sale AND b.paid=j.cash_paid
WHERE j.org IN (SELECT value FROM json_each(?1) WHERE type='text')
 -- Constrain all three index keys before evaluating the live portal. No attempt
 -- is eligible beyond its original invitation's 48-hour validity window.
 AND (j.topic='invite' OR EXISTS(SELECT 1 FROM kb_fulfillment_doc_notice n
   WHERE n.attempt=j.attempt AND n.org=j.org AND n.sale=j.sale))
 AND j.state IN ('pending','blocked','sending','accepted','unknown')
 AND j.due BETWEEN unixepoch()-172800 AND unixepoch()
 AND (j.state IN ('pending','blocked','sending')
  OR (j.state IN ('accepted','unknown') AND j.provider_id IS NOT NULL AND j.probes<12))
ORDER BY j.due, j.attempt LIMIT 8
