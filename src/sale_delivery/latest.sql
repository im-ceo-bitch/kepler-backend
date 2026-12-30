SELECT channel, CASE WHEN state='sending' AND changed<unixepoch()-60 THEN 'unknown' ELSE state END state, changed
FROM kb_connect_job j
WHERE org=?1 AND sale=?2 AND invite=?3 AND topic='document' AND state<>'withdrawn'
 AND EXISTS(SELECT 1 FROM kb_fulfillment_doc_notice n
   WHERE n.attempt=j.attempt AND n.org=j.org AND n.sale=j.sale)
 AND rowid=(SELECT max(k.rowid) FROM kb_connect_job k
  WHERE k.org=j.org AND k.sale=j.sale AND k.invite=j.invite AND k.channel=j.channel AND k.topic='document')
ORDER BY channel
