-- Shared authorization for both APNs delivery and authenticated tap.
-- ?1 random event ID, ?2 server time (ms), ?3 active lease, ?4 caller's
-- verified account or guest session digest. Both paths check the same source.
SELECT q.event_id,q.kind,q.expires_ms,q.at_ms,q.sender,q.target,
       r.id AS room,r.booking_id,r.until_ms,
       d.device_token,d.environment,d.locale
FROM family_push_outbox_v8 q
JOIN family_push_devices_v8 d ON d.installation=q.installation
JOIN family_observers_v2 o ON o.id=d.principal
JOIN family_members_v7 m ON m.id=q.target AND m.principal=o.id
JOIN family_members_v7 a ON a.id=q.sender AND a.room_id=m.room_id
JOIN family_rooms_v7 r ON r.id=m.room_id
JOIN pilgrim_trips t ON t.booking_id=r.booking_id AND t.pilgrim_id=r.owner_id
WHERE q.event_id=?1 AND q.expires_ms>?2 AND r.until_ms>?2
  AND ((?3<>'' AND q.lease=?3 AND q.state='pending' AND q.next_ms>?2)
    OR (?3='' AND ?4<>'' AND (d.account_hash=?4 OR d.guest_hash=?4)
         AND (q.state='sent' OR (q.state='pending' AND q.attempts>0))))
  AND t.completed_at IS NULL AND t.status IN ('booking_confirmed','ready_to_travel','in_trip')
  AND NOT EXISTS(SELECT 1 FROM booking_tombstones x WHERE x.booking_id=t.booking_id)
  AND ((o.account_id IS NULL AND EXISTS(SELECT 1 FROM family_devices_v2 g
       WHERE g.token_hash=d.guest_hash AND g.observer_id=o.id AND g.upgraded_ms IS NULL AND g.expires_ms>?2))
    OR (o.account_id IS NOT NULL AND EXISTS(SELECT 1 FROM iumrah_account_sessions s
       WHERE s.token_hash=d.account_hash AND s.pilgrim_id=o.account_id AND s.revoked_at IS NULL
         AND s.expires_at>strftime('%Y-%m-%dT%H:%M:%fZ',?2/1000.0,'unixepoch'))))
  AND CASE q.kind
    WHEN 'meeting' THEN EXISTS(SELECT 1 FROM family_meetings_v7 z
      WHERE z.room_id=r.id AND z.author=a.id AND z.at_ms=q.at_ms)
    WHEN 'help' THEN EXISTS(SELECT 1 FROM family_signals_v7 z
      WHERE z.member=a.id AND z.at_ms=q.at_ms AND z.kind='help' AND z.expires_ms>?2)
    ELSE EXISTS(SELECT 1 FROM family_requests_v7 z
      WHERE z.sender=a.id AND z.target=m.id AND z.at_ms=q.at_ms
        AND z.dismissed=0 AND z.expires_ms>?2
        -- Match projection.sql exactly. A superseded alert must not open
        -- another person's more recent request for the same capability.
        AND NOT EXISTS(SELECT 1 FROM family_requests_v7 newer
          WHERE newer.target=z.target AND newer.kind=z.kind
            AND newer.dismissed=0 AND newer.expires_ms>?2
            AND (newer.at_ms>z.at_ms OR (newer.at_ms=z.at_ms AND newer.sender<z.sender)))
        AND ((q.kind='askSound' AND z.kind='sound' AND m.sound=1)
          OR (q.kind='askNearby' AND z.kind='nearby')))
  END
