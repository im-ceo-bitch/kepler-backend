-- ?1 current account, ?2 digest of installation credential, ?3 now,
-- ?4 IDs of rooms just verified against BOOKINGS_DB. Only the caller sees
-- their own sound/nearby requests. Tokens never appear on this path.
WITH principal AS (
  SELECT id FROM family_observers_v2 WHERE account_id=?1 AND ?1>0
  UNION ALL
  SELECT o.id FROM family_devices_v2 d JOIN family_observers_v2 o ON o.id=d.observer_id
    WHERE ?1=0 AND d.token_hash=?2 AND d.upgraded_ms IS NULL AND d.expires_ms>?3 AND o.account_id IS NULL
), inbox AS (
  SELECT q.sender,q.target,q.kind,q.at_ms,
    row_number() OVER (PARTITION BY q.target,q.kind ORDER BY q.at_ms DESC,q.sender) AS ordinal
  FROM family_requests_v7 q JOIN family_members_v7 m ON m.id=q.target
  WHERE m.principal IN principal AND q.dismissed=0 AND q.expires_ms>?3
)
SELECT r.id AS room, r.until_ms, mine.id AS me, host.id AS owner, m.id,m.name,m.sound,
  CASE WHEN r.owner_id=?1 THEN r.booking_id END AS booking,
  z.latitude AS lat,z.longitude AS lon,z.label,z.at_ms AS meeting_at,
  wh.kind AS signal,wh.at_ms AS signal_at, l.until_ms AS sharing_until,
  p.latitude,p.longitude,p.accuracy_m,p.measured_ms,p.battery,
  a.sender AS sound_from,a.at_ms AS sound_at, b.sender AS nearby_from,b.at_ms AS nearby_at
FROM family_rooms_v7 r
JOIN pilgrim_trips t ON t.booking_id=r.booking_id AND t.pilgrim_id=r.owner_id
JOIN family_members_v7 mine ON mine.room_id=r.id AND mine.principal IN principal
JOIN family_observers_v2 o ON o.account_id=r.owner_id
JOIN family_members_v7 host ON host.room_id=r.id AND host.principal=o.id
JOIN family_members_v7 m ON m.room_id=r.id
LEFT JOIN family_meetings_v7 z ON z.room_id=r.id
LEFT JOIN family_signals_v7 wh ON wh.member=m.id AND wh.expires_ms>?3
LEFT JOIN family_streams_v7 l ON l.member=m.id AND l.until_ms>?3
  AND (mine.id=m.id OR EXISTS(SELECT 1 FROM family_audience_v7 v WHERE v.member=m.id AND v.target=mine.id))
LEFT JOIN family_points_v7 p ON p.member=l.member
LEFT JOIN inbox a ON m.id=mine.id AND a.target=m.id AND a.kind='sound' AND a.ordinal=1 AND m.sound=1
LEFT JOIN inbox b ON m.id=mine.id AND b.target=m.id AND b.kind='nearby' AND b.ordinal=1
WHERE r.until_ms>?3 AND r.id IN (SELECT value FROM json_each(?4))
  AND t.completed_at IS NULL AND t.status IN ('booking_confirmed','ready_to_travel','in_trip')
  AND NOT EXISTS(SELECT 1 FROM booking_tombstones d WHERE d.booking_id=t.booking_id)
ORDER BY mine.joined_ms DESC,r.id,m.id=host.id DESC,m.joined_ms,m.id
