SELECT j.*,b.reductionMinor,b.total-b.paid AS net_due FROM kb_messenger_live j
JOIN kb_collection_balance b ON b.org=j.org AND b.id=j.sale AND b.paid=j.cash_paid
WHERE j.org IN (SELECT value FROM json_each(?1) WHERE type='text')
 AND j.state IN ('pending','blocked','sending') AND j.due BETWEEN unixepoch()-172800 AND unixepoch()
ORDER BY j.due,j.attempt LIMIT 4
