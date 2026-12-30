SELECT x.attempt FROM kb_connect_delivery x
JOIN kb_connect_invite i ON i.org=x.org AND i.sale=x.sale AND i.id=x.invite
JOIN kb_active_sale s ON s.org=x.org AND s.id=x.sale AND s.actor=i.actor
JOIN kb_sale_portal_state b ON b.org=x.org AND b.sale=x.sale AND b.actor=i.actor
JOIN kb_native_access a ON a.org=x.org AND a.uid=i.actor
WHERE x.attempt=?1 AND x.state='sending' AND i.expires>unixepoch() AND i.revoked IS NULL AND i.claimed IS NULL
 AND b.state='reserved' AND b.ready=1 AND b.reconciled=1 AND b.paid BETWEEN 0 AND b.total
 AND b.revision=CAST(?2 AS INTEGER) AND b.paid=CAST(?3 AS INTEGER) AND s.contact=?4 AND i.token_hash=?5
 AND a.hash=?6 AND a.device=?7 AND a.role IN ('owner','admin','operator')
