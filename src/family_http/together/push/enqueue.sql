-- Runs in the same D1 batch as the mutation. Bind to its exact timestamp
-- and source. The D1 driver may run internal statements between operations,
-- so authorization never depends on connection-local changes() state.
INSERT OR IGNORE INTO family_push_outbox_v8
  (event_id,installation,sender,target,kind,at_ms,expires_ms,next_ms)
SELECT lower(hex(randomblob(4))||'-'||hex(randomblob(2))||'-4'||substr(hex(randomblob(2)),2)
    ||'-'||substr('89ab',1+(random()&3),1)||substr(hex(randomblob(2)),2)||'-'||hex(randomblob(6))),
    d.installation,a.me,m.id,?5,?3,min(a.until_ms,?7),?3
FROM actor a JOIN family_members_v7 m ON m.room_id=a.room AND m.id<>a.me
JOIN family_push_devices_v8 d ON d.principal=m.principal
WHERE (?6='' OR m.id=?6)
  AND CASE ?5
    WHEN 'meeting' THEN EXISTS(SELECT 1 FROM family_meetings_v7 z
      WHERE z.room_id=a.room AND z.author=a.me AND z.at_ms=?3)
    WHEN 'help' THEN EXISTS(SELECT 1 FROM family_signals_v7 z
      WHERE z.member=a.me AND z.at_ms=?3 AND z.kind='help')
    ELSE EXISTS(SELECT 1 FROM family_requests_v7 z
      WHERE z.sender=a.me AND z.target=m.id AND z.at_ms=?3 AND z.dismissed=0
        AND ((?5='askSound' AND z.kind='sound' AND m.sound=1)
          OR (?5='askNearby' AND z.kind='nearby')))
  END
