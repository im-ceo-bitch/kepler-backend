-- The old hold already counts in i.held when still active. Never count it
-- twice, and never rely on the screen's previous inventory snapshot.
INSERT INTO kb_sale_hold(org,sale,until_s,basis)
SELECT s.org,s.id,min(i.now+900,(i.lastDay+1)*86400-10800),s.revision
FROM kb_native_access a JOIN kb_active_sale s ON s.org=a.org AND s.actor=a.uid AND s.id=?4
JOIN kb_sale_inventory i ON i.org=s.org AND i.groupID=s.group_id
LEFT JOIN kb_open_hold h ON h.org=s.org AND h.sale=s.id AND h.group_revision=i.groupRevision
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role IN ('owner','admin','operator')
  AND s.state='draft' AND s.revision=CAST(?5 AS INTEGER)
  AND NOT EXISTS(SELECT 1 FROM kb_departure_stage z WHERE z.org=i.org AND z.departure=i.groupID
         AND z.phase IN ('departed','returned','closed'))
  AND i.enabled=1 AND s.group_revision=i.groupRevision AND s.capacity=i.capacity
  AND i.lastDay>=CAST((i.now+10800)/86400 AS INTEGER)
  AND i.held+i.reserved+s.party-coalesce(h.party,0)<=i.capacity
ON CONFLICT(org,sale) DO UPDATE SET until_s=excluded.until_s,basis=excluded.basis
RETURNING sale
