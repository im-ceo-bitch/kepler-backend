SELECT b.* FROM kb_sale_portal_state b JOIN kb_native_access a ON a.org=b.org AND a.uid=b.actor
WHERE a.hash=?1 AND a.device=?2 AND b.org=?3 AND b.sale=?4 AND a.role IN ('owner','admin','operator')
