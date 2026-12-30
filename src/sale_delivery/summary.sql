WITH items AS (
 SELECT x.channel,x.state,x.changed,x.attempt,'invite' topic FROM kb_connect_delivery x
 WHERE x.org=?1 AND x.sale=?2 AND x.invite=?3
 UNION ALL
 SELECT channel,state,changed,attempt,topic FROM kb_connect_job j
 WHERE org=?1 AND sale=?2 AND invite=?3 AND topic='document' AND state<>'withdrawn'
 AND EXISTS(SELECT 1 FROM kb_fulfillment_doc_notice n WHERE n.attempt=j.attempt AND n.org=j.org AND n.sale=j.sale)
 AND rowid=(SELECT max(k.rowid) FROM kb_connect_job k
  WHERE k.org=j.org AND k.sale=j.sale AND k.invite=j.invite AND k.channel=j.channel AND k.topic='document')
 UNION ALL
 SELECT channel,state,changed,attempt,topic FROM kb_messenger_job j
 WHERE org=?1 AND sale=?2 AND invite=?3 AND (channel='telegram' OR topic='document') AND state<>'withdrawn'
 AND (channel='whatsapp' OR EXISTS(SELECT 1 FROM kb_telegram_link l WHERE l.binding=j.binding))
 AND (topic='invite' OR EXISTS(SELECT 1 FROM kb_messenger_live m WHERE m.attempt=j.attempt))
 AND rowid=(SELECT max(k.rowid) FROM kb_messenger_job k
  WHERE k.org=j.org AND k.sale=j.sale AND k.invite=j.invite AND k.channel=j.channel AND k.topic=j.topic)
)
SELECT i.channel,i.topic,CASE WHEN i.state='sending' AND i.changed<unixepoch()-60 THEN 'unknown' ELSE i.state END state,
 i.changed,coalesce(r.request,i.attempt) attempt,coalesce(r.seq,0) retries,
 CASE WHEN i.state='failed' AND coalesce(r.seq,0)<3 THEN
   CASE WHEN i.channel IN ('telegram','whatsapp')
    THEN EXISTS(SELECT 1 FROM kb_messenger_live j WHERE j.attempt=i.attempt)
    ELSE EXISTS(SELECT 1 FROM kb_connect_live_job j WHERE j.attempt=i.attempt) END
 ELSE 0 END retryable
FROM items i LEFT JOIN kb_delivery_retry r ON r.attempt=i.attempt
 AND r.seq=(SELECT max(seq) FROM kb_delivery_retry WHERE attempt=i.attempt)
ORDER BY i.channel
