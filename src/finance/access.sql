SELECT uid,org,revision,mode,role,role='owner' owner,cashier,unixepoch() AS now,
 role='owner' OR (role IN ('admin','operator') AND mode IN ('managers','hybrid'))
   OR (cashier=1 AND mode IN ('cashier','hybrid')) AS canCollect,
 role IN ('owner','admin','operator') AS canRequest
 FROM kb_fin_permitted WHERE hash=?1 AND device=?2 AND org=?3
