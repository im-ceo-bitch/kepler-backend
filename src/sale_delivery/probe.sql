UPDATE kb_connect_job SET due=unixepoch()+min(7200,60 << (probes+1)),probes=probes+1
 WHERE attempt=?1 AND state IN ('accepted','unknown') AND provider_id=?2
 AND probes<12 AND due<=unixepoch() AND EXISTS(SELECT 1 FROM kb_connect_live_job WHERE attempt=?1)
 RETURNING attempt
