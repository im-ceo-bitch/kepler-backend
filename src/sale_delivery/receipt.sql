INSERT INTO kb_wa_receipt(provider_id,state,scope)
SELECT ?1,?2,?3
 WHERE EXISTS(SELECT 1 FROM kb_connect_delivery WHERE channel='whatsapp' AND provider_id=?1
    AND state IN ('accepted','unknown') AND org IN (SELECT value FROM json_each(?3)))
 OR EXISTS(SELECT 1 FROM kb_messenger_job WHERE channel='whatsapp' AND provider_id=?1
    AND state IN ('accepted','unknown') AND org IN (SELECT value FROM json_each(?3)))
 OR EXISTS(SELECT 1 FROM kb_messenger_job WHERE channel='whatsapp' AND state='sending'
    AND changed>=unixepoch()-60 AND org IN (SELECT value FROM json_each(?3)))
ON CONFLICT DO NOTHING
