UPDATE kb_connect_job SET state='sending',changed=unixepoch(),due=unixepoch()+60
WHERE attempt=?1 AND topic='document' AND state IN ('pending','blocked') AND due<=unixepoch()
 AND EXISTS (SELECT 1 FROM kb_connect_live_job j WHERE j.attempt=?1 AND j.revision=CAST(?2 AS INTEGER)
  AND j.cash_paid=CAST(?3 AS INTEGER) AND j.contact=?4 AND j.token_hash=?5)
 AND EXISTS(SELECT 1 FROM kb_fulfillment_doc_notice n
   WHERE n.attempt=kb_connect_job.attempt AND n.org=kb_connect_job.org AND n.sale=kb_connect_job.sale)
RETURNING attempt
