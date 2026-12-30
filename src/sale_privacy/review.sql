-- Executed as the last statement of the same transaction as the guarded traveler
-- write. A fresh AES-GCM envelope is its unique witness, never a caller-controlled ID.
INSERT INTO kb_scan_event(org,sale,slot,revision,kind,method,days)
 SELECT t.org,t.sale,t.slot,t.revision,'verified',?6,CAST(?7 AS INTEGER)
 FROM kb_active_traveler t WHERE t.org=?1 AND t.sale=?2 AND t.slot=CAST(?3 AS INTEGER)
 AND t.revision=CAST(?4 AS INTEGER)+1 AND t.data=?5
 RETURNING slot
