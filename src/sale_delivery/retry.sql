WITH jobs AS (
 SELECT j.attempt,j.org,j.sale,j.invite,j.channel,j.topic,j.actor,j.provider_id
 FROM kb_connect_live_job j WHERE j.org=?3 AND j.sale=?4 AND j.invite=?5
 AND j.channel=?6 AND j.topic=?7 AND j.state='failed'
 AND (j.topic='invite' OR EXISTS(SELECT 1 FROM kb_fulfillment_doc_notice n WHERE n.attempt=j.attempt AND n.org=j.org AND n.sale=j.sale))
 AND j.attempt=(SELECT k.attempt FROM kb_connect_job k WHERE k.org=j.org AND k.sale=j.sale AND k.invite=j.invite AND k.channel=j.channel AND k.topic=j.topic ORDER BY k.rowid DESC LIMIT 1)
 UNION ALL
 SELECT j.attempt,j.org,j.sale,j.invite,j.channel,j.topic,j.actor,j.provider_id
 FROM kb_messenger_live j WHERE j.org=?3 AND j.sale=?4 AND j.invite=?5
 AND j.channel=?6 AND j.topic=?7 AND j.state='failed'
 AND j.attempt=(SELECT k.attempt FROM kb_messenger_job k WHERE k.org=j.org AND k.sale=j.sale AND k.invite=j.invite AND k.channel=j.channel AND k.topic=j.topic ORDER BY k.rowid DESC LIMIT 1)
)
INSERT INTO kb_delivery_retry(attempt,seq,request,actor,previous_provider)
SELECT j.attempt,coalesce(r.seq,0)+1,?9,j.actor,j.provider_id FROM jobs j
JOIN kb_native_access a ON a.org=j.org AND a.uid=j.actor
LEFT JOIN kb_delivery_retry r ON r.attempt=j.attempt AND r.seq=(SELECT max(seq) FROM kb_delivery_retry WHERE attempt=j.attempt)
WHERE a.hash=?1 AND a.device=?2 AND a.role IN ('owner','admin','operator')
 AND coalesce(r.request,j.attempt)=?8 AND coalesce(r.seq,0)<3
ON CONFLICT DO NOTHING RETURNING request
