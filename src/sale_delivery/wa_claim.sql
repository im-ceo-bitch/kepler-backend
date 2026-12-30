UPDATE kb_connect_delivery SET state='sending',changed=unixepoch()
WHERE attempt=?1 AND state IN ('pending','blocked')
 AND EXISTS (SELECT 1 FROM kb_messenger_live j WHERE j.attempt=?1 AND j.channel='whatsapp' AND j.topic='invite'
  AND j.state IN ('pending','blocked') AND j.due<=unixepoch()
  AND j.revision=CAST(?2 AS INTEGER) AND j.cash_paid=CAST(?3 AS INTEGER) AND j.contact=?4 AND j.token_hash=?5)
RETURNING attempt
