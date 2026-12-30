-- The predicate is evaluated in the same statement as the transition.
INSERT INTO kb_active_sandbox_event(org,sale,id,revision,action,amount_minor,slot)
SELECT s.org,s.id,?5,s.revision+1,?7,CAST(nullif(?8,'') AS INTEGER),CAST(nullif(?9,'') AS INTEGER)
FROM kb_native_access a JOIN kb_active_sandbox s ON s.org=a.org AND s.actor=a.uid
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role IN ('owner','admin','operator')
 AND s.id=?4 AND s.revision=CAST(?6 AS INTEGER) AND s.phase NOT IN ('closed','cancelled')
ON CONFLICT DO NOTHING RETURNING id
