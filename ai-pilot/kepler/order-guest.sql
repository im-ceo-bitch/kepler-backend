SELECT g.expires_at AS pilotExpiresAt, strftime('%Y-%m-%dT%H:%M:%SZ','now') AS observedAt
FROM pilot_guest_access g JOIN bookings b ON b.id=g.booking_id
WHERE g.booking_id=?1 AND g.token_hash=?2 AND b.access_token_hash=g.token_hash
  AND g.issued_at<=unixepoch() AND g.expires_at>unixepoch() AND g.revoked_at IS NULL
  AND g.expires_at-g.issued_at BETWEEN 1 AND 3600 AND b.status='AVAILABILITY_CHECK' LIMIT 1
