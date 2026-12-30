INSERT OR IGNORE INTO kb_sale_portal_payment(org,sale,actor,version,last_entry,amount,evidence,checked)
 SELECT b.org,b.sale,b.actor,b.version,b.last_entry,b.paid,?6,unixepoch()
 FROM kb_sale_portal_state b JOIN kb_native_access a ON a.org=b.org AND a.uid=b.actor
 WHERE a.hash=?1 AND a.device=?2 AND a.role IN ('owner','admin','operator')
 AND b.org=?3 AND b.sale=?4 AND b.revision=CAST(?5 AS INTEGER) AND b.state='reserved'
 AND b.scope='uz' AND b.ready=1 AND b.reconciled=0
 AND b.paid>0 AND b.paid=CAST(?7 AS INTEGER) AND b.last_entry=CAST(?8 AS INTEGER)
 RETURNING version
