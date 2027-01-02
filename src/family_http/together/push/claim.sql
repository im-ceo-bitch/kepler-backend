-- Atomic lease, shared by request continuations and the scheduled worker.
UPDATE family_push_outbox_v8
   SET lease=?1, next_ms=?2+30000, attempts=attempts+1
 WHERE event_id IN (
   SELECT q.event_id FROM family_push_outbox_v8 q
   JOIN family_members_v7 m ON m.id=q.target
   WHERE q.state='pending' AND q.next_ms<=?2 AND q.expires_ms>?2 AND q.attempts<3
     AND (?3='' OR m.room_id=?3) AND (?4='' OR m.principal=?4)
   ORDER BY q.next_ms LIMIT 32
 )
RETURNING event_id,attempts
