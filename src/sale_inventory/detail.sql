SELECT i.groupID,i.groupRevision,i.capacity,i.reserved,i.held,i.now,
       (i.enabled=1 AND NOT EXISTS(SELECT 1 FROM kb_departure_stage z WHERE z.org=i.org AND z.departure=i.groupID
         AND z.phase IN ('departed','returned','closed')) AND i.lastDay>=CAST((i.now+10800)/86400 AS INTEGER)) AS open,
       (s.group_revision=i.groupRevision AND s.capacity=i.capacity) AS current,h.until_s AS expiresAt
FROM kb_native_access a
JOIN kb_active_sale s ON s.org=a.org AND s.actor=a.uid AND s.id=?4
JOIN kb_sale_inventory i ON i.org=s.org AND i.groupID=s.group_id
LEFT JOIN kb_open_hold h ON h.org=s.org AND h.sale=s.id AND h.group_revision=i.groupRevision
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role IN ('owner','admin','operator')
