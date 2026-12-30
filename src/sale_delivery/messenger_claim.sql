UPDATE kb_messenger_job SET state='sending',changed=unixepoch(),due=unixepoch()+60
WHERE attempt=?1 AND state IN ('pending','blocked') AND due<=unixepoch()
 AND NOT (topic='invite' AND channel='whatsapp')
 AND EXISTS(SELECT 1 FROM kb_messenger_live j WHERE j.attempt=?1 AND j.revision=CAST(?2 AS INTEGER)
  AND j.cash_paid=CAST(?3 AS INTEGER) AND j.contact=?4 AND j.token_hash=?5)
RETURNING attempt
