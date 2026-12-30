SELECT s.* FROM kb_native_access a JOIN kb_active_sandbox_summary s ON s.org=a.org AND s.actor=a.uid
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role IN ('owner','admin','operator') AND s.id=?4
