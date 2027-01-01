SELECT x.actor AS uid,x.fingerprint,x.data
 FROM kb_collection_log x JOIN kb_collection_permitted a ON a.org=x.org AND a.id=x.sale
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.id=?4 AND x.command=?5
