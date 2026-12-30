INSERT OR IGNORE INTO kb_sale_portal(org,sale,actor,scope,version,valid,evidence,invoice_key,amount,checked)
 SELECT b.org,b.sale,b.actor,?6,b.revision+1,1,?7,NULLIF(?8,''),b.total,unixepoch()
 FROM kb_sale_portal_state b JOIN kb_native_access a ON a.org=b.org AND a.uid=b.actor
 JOIN kb_active_sale s ON s.org=b.org AND s.id=b.sale
 WHERE a.hash=?1 AND a.device=?2 AND a.role IN ('owner','admin','operator')
 AND b.org=?3 AND b.sale=?4 AND b.revision=CAST(?5 AS INTEGER)
 AND b.total=CAST(?9 AS INTEGER) AND s.contact IS NOT NULL
 AND s.party=(SELECT count(*) FROM kb_active_traveler t WHERE t.org=s.org AND t.sale=s.id)
 AND (b.state='draft' OR (b.state='reserved' AND b.ready=0))
 AND ((?6='uz' AND b.region IN ('uz','unknown')) OR (?6='other' AND b.region='unknown'))
 AND NOT EXISTS(SELECT 1 FROM kb_sale_portal i WHERE i.org=b.org AND i.sale<>b.sale AND i.invoice_key=?8)
 ON CONFLICT(org,sale) DO UPDATE SET scope=excluded.scope,version=excluded.version,
 valid=1,evidence=excluded.evidence,invoice_key=excluded.invoice_key,amount=excluded.amount,checked=excluded.checked
 RETURNING version
