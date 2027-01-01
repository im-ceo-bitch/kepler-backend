SELECT e.id,e.seq,e.fingerprint
 FROM kb_fin_permitted a JOIN kb_fin_event e ON e.org=a.org AND e.actor=a.uid
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND e.id=?4
