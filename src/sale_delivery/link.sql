INSERT INTO kb_telegram_link(org,sale,invite,slot,traveler_version,token_hash,proof,valid_until,binding,bot)
SELECT v.org,v.sale,v.invite,v.slot,v.traveler_version,?2,v.challenge,min(v.access_until,v.expires,unixepoch()+300),?3,?4
FROM kb_trip_verified v WHERE v.access_hash=?1 AND v.org=?5
 AND (SELECT count(*) FROM kb_messenger_job j WHERE j.org=v.org AND j.sale=v.sale AND j.invite=v.invite
        AND j.channel='telegram' AND j.topic='invite')<3
ON CONFLICT(org,sale,invite) DO UPDATE SET slot=excluded.slot,traveler_version=excluded.traveler_version,
 token_hash=excluded.token_hash,proof=excluded.proof,valid_until=excluded.valid_until,
 binding=excluded.binding,bot=excluded.bot,issued=unixepoch()
 WHERE kb_telegram_link.paired IS NULL AND kb_telegram_link.issued<=unixepoch()-5
  AND (kb_telegram_link.slot=excluded.slot OR kb_telegram_link.valid_until<=unixepoch())
RETURNING binding
