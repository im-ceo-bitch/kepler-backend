UPDATE kb_telegram_link AS l SET token_hash=NULL,proof=NULL,valid_until=NULL,paired=unixepoch(),chat_cipher=?3
 WHERE l.token_hash=?1 AND l.binding=?2 AND l.paired IS NULL AND l.valid_until>unixepoch() AND l.bot=?4
 AND EXISTS(SELECT 1 FROM kb_trip_verified v
  WHERE v.challenge=l.proof AND v.org=l.org AND v.sale=l.sale AND v.invite=l.invite
    AND v.slot=l.slot AND v.traveler_version=l.traveler_version)
RETURNING binding
