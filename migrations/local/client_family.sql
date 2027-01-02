-- HOTELS_DB. Additive, repeatable. A family installation never gets a booking
-- token, a pilgrim profile, or a row in the regular customer session table.
CREATE TABLE IF NOT EXISTS family_observers_v2 (
  id TEXT PRIMARY KEY, account_id INTEGER UNIQUE REFERENCES pilgrims(id) ON DELETE CASCADE,
  created_ms INTEGER NOT NULL, activated_ms INTEGER,
  CHECK ((account_id IS NULL) = (activated_ms IS NULL))
);
CREATE TABLE IF NOT EXISTS family_devices_v2 (
  token_hash TEXT PRIMARY KEY, observer_id TEXT NOT NULL REFERENCES family_observers_v2(id) ON DELETE CASCADE,
  expires_ms INTEGER NOT NULL, upgraded_ms INTEGER
);
CREATE INDEX IF NOT EXISTS family_devices_by_observer ON family_devices_v2(observer_id);
CREATE INDEX IF NOT EXISTS family_devices_expire ON family_devices_v2(expires_ms);
CREATE TABLE IF NOT EXISTS family_invitations_v2 (
  id TEXT PRIMARY KEY, code_hash TEXT NOT NULL UNIQUE, owner_id INTEGER NOT NULL REFERENCES pilgrims(id) ON DELETE CASCADE,
  booking_id TEXT NOT NULL REFERENCES pilgrim_trips(booking_id) ON DELETE CASCADE,
  contact_hash TEXT, masked_contact TEXT, target_id INTEGER REFERENCES pilgrims(id) ON DELETE CASCADE,
  observer_id TEXT REFERENCES family_observers_v2(id) ON DELETE CASCADE,
  state TEXT NOT NULL CHECK(state IN ('issued','pending','active','declined','expired','revoked')),
  verification TEXT, created_ms INTEGER NOT NULL, expires_ms INTEGER NOT NULL, changed_ms INTEGER NOT NULL,
  CHECK ((contact_hash IS NULL) = (masked_contact IS NULL)),
  CHECK ((state = 'pending') = (verification IS NOT NULL)),
  CHECK (state NOT IN ('pending','active') OR observer_id IS NOT NULL),
  CHECK (state <> 'pending' OR contact_hash IS NULL),
  CHECK (expires_ms > created_ms)
);
CREATE INDEX IF NOT EXISTS family_sent_v2 ON family_invitations_v2(owner_id,changed_ms);
CREATE INDEX IF NOT EXISTS family_received_v2 ON family_invitations_v2(observer_id,changed_ms);
CREATE INDEX IF NOT EXISTS family_expiry_v2 ON family_invitations_v2(state,expires_ms);
CREATE TABLE IF NOT EXISTS family_limits_v2 (
  subject TEXT PRIMARY KEY, until_ms INTEGER NOT NULL, attempts INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS family_limits_expire ON family_limits_v2(until_ms);

-- Block 03. The booking holder may share a reservation and their own signals.
-- A different adult must have their OWN verified membership, provisioned by
-- trusted enrollment, never inferred from a contact entered on a passenger form.
CREATE TABLE IF NOT EXISTS family_participants_v3 (
  booking_id TEXT NOT NULL REFERENCES pilgrim_trips(booking_id) ON DELETE CASCADE,
  booking_owner_id INTEGER NOT NULL REFERENCES pilgrims(id) ON DELETE CASCADE,
  participant_id INTEGER NOT NULL REFERENCES pilgrims(id) ON DELETE CASCADE,
  verified_ms INTEGER NOT NULL CHECK (verified_ms > 0),
  PRIMARY KEY(booking_id, participant_id),
  CHECK (participant_id <> booking_owner_id)
);
CREATE TABLE IF NOT EXISTS family_permissions_v3 (
  invitation_id TEXT PRIMARY KEY REFERENCES family_invitations_v2(id) ON DELETE CASCADE,
  policy_json TEXT NOT NULL CHECK (json_valid(policy_json) AND json_type(policy_json)='object'),
  label TEXT CHECK (length(label) BETWEEN 1 AND 40),
  revision INTEGER NOT NULL DEFAULT 1 CHECK (revision > 0),
  paused INTEGER NOT NULL DEFAULT 0 CHECK (paused IN (0,1)),
  -- NULL only for migrated, unedited "trip" policies. Every read still checks
  -- the current end of the trip against the independent reservation source.
  deadline_ms INTEGER CHECK (deadline_ms > 0),
  edited_ms INTEGER NOT NULL,
  member_ms INTEGER NOT NULL DEFAULT 0 CHECK (member_ms >= 0)
);
CREATE INDEX IF NOT EXISTS family_deadline_v3 ON family_permissions_v3(deadline_ms);
-- One live invitation per sender and recipient within a trip. The pair of
-- parents on the same itinerary cannot displace one another's consent.
CREATE UNIQUE INDEX IF NOT EXISTS family_grant_v3 ON family_invitations_v2(booking_id,owner_id,observer_id)
  WHERE state IN ('active','pending');
DROP INDEX IF EXISTS family_grant_v2;

-- Seed the original status+dates authorization only once. A later missing
-- policy means no grant. Replaying this migration never recreates a lost ACL.
CREATE TABLE IF NOT EXISTS family_schema_v3 (stage INTEGER PRIMARY KEY);
INSERT OR IGNORE INTO family_permissions_v3(invitation_id,policy_json,edited_ms)
  SELECT id,'{"rights":["status","route"],"duration":"trip","locationPaused":false}',changed_ms
  FROM family_invitations_v2 WHERE NOT EXISTS (SELECT 1 FROM family_schema_v3 WHERE stage=3);
INSERT OR IGNORE INTO family_schema_v3(stage) VALUES (3);

-- Each measured point belongs to exactly one grant revision. No position is
-- retrieved by booking_id, propagated to another invite, or used as proof of
-- arrival. History is retained only while explicitly enabled.
CREATE TABLE IF NOT EXISTS family_points_v3 (
  invitation_id TEXT NOT NULL REFERENCES family_permissions_v3(invitation_id) ON DELETE CASCADE,
  revision INTEGER NOT NULL,
  measured_ms INTEGER NOT NULL,
  expires_ms INTEGER NOT NULL CHECK (expires_ms > measured_ms AND expires_ms <= measured_ms + 86400000),
  latitude REAL NOT NULL CHECK (latitude BETWEEN -90 AND 90),
  longitude REAL NOT NULL CHECK (longitude BETWEEN -180 AND 180),
  accuracy_m REAL NOT NULL CHECK (accuracy_m BETWEEN 0 AND 100000),
  battery INTEGER CHECK (battery BETWEEN 0 AND 100),
  PRIMARY KEY(invitation_id,measured_ms)
);
CREATE INDEX IF NOT EXISTS family_points_expire_v3 ON family_points_v3(expires_ms);
CREATE TRIGGER IF NOT EXISTS family_points_withdraw_v3 AFTER UPDATE OF state ON family_invitations_v2
WHEN NEW.state <> 'active' BEGIN
  DELETE FROM family_points_v3 WHERE invitation_id=OLD.id;
END;
CREATE TRIGGER IF NOT EXISTS family_points_edit_v3 AFTER UPDATE ON family_permissions_v3 BEGIN
  DELETE FROM family_points_v3 WHERE invitation_id=OLD.invitation_id;
END;
CREATE TRIGGER IF NOT EXISTS family_member_remove_v3 AFTER DELETE ON family_participants_v3 BEGIN
  UPDATE family_invitations_v2 SET state='revoked',verification=NULL
    WHERE booking_id=OLD.booking_id AND owner_id=OLD.participant_id AND state IN ('issued','pending','active');
END;
CREATE TRIGGER IF NOT EXISTS family_member_change_v3 AFTER UPDATE ON family_participants_v3 BEGIN
  UPDATE family_invitations_v2 SET state='revoked',verification=NULL
    WHERE booking_id=OLD.booking_id AND owner_id=OLD.participant_id AND state IN ('issued','pending','active');
END;
CREATE TRIGGER IF NOT EXISTS family_trip_change_v3 AFTER UPDATE OF status,completed_at,pilgrim_id ON pilgrim_trips
WHEN OLD.pilgrim_id <> NEW.pilgrim_id OR NEW.status NOT IN ('booking_confirmed','ready_to_travel','in_trip') OR NEW.completed_at IS NOT NULL BEGIN
  UPDATE family_invitations_v2 SET state='revoked',verification=NULL
    WHERE booking_id=OLD.booking_id AND state IN ('issued','pending','active');
  DELETE FROM family_participants_v3 WHERE booking_id=OLD.booking_id;
END;
CREATE TRIGGER IF NOT EXISTS family_trip_removed_v3 AFTER INSERT ON booking_tombstones BEGIN
  UPDATE family_invitations_v2 SET state='revoked',verification=NULL
    WHERE booking_id=NEW.booking_id AND state IN ('issued','pending','active');
  DELETE FROM family_participants_v3 WHERE booking_id=NEW.booking_id;
END;
-- If history was not explicitly chosen, replace rather than accumulate.
CREATE TRIGGER IF NOT EXISTS family_points_single_v3 AFTER INSERT ON family_points_v3
WHEN NOT EXISTS (SELECT 1 FROM family_permissions_v3 g, json_each(g.policy_json,'$.rights') r
                 WHERE g.invitation_id=NEW.invitation_id AND r.value='history') BEGIN
  DELETE FROM family_points_v3 WHERE invitation_id=NEW.invitation_id AND measured_ms<NEW.measured_ms;
END;

-- Block 04. A report goes to one invitation. No text, coordinates, device
-- clock or family-wide flag. A clear supersedes an older in-flight write.
CREATE TABLE IF NOT EXISTS family_signals_v4 (
  invitation_id TEXT PRIMARY KEY REFERENCES family_permissions_v3(invitation_id) ON DELETE CASCADE,
  revision INTEGER NOT NULL CHECK(revision>0),
  kind TEXT NOT NULL CHECK(kind IN ('arrived','ok','help','clear')),
  at_ms INTEGER NOT NULL,
  expires_ms INTEGER NOT NULL CHECK(expires_ms>at_ms AND expires_ms<=at_ms+86400000)
);
CREATE INDEX IF NOT EXISTS family_signals_expire_v4 ON family_signals_v4(expires_ms);

-- An expired invitation can only ever yield a restricted recap. This marker
-- records the revision active at closure, not a second copy of the booking.
-- Reading still requires a completed trip and a fresh check of BOTH sources.
CREATE TABLE IF NOT EXISTS family_recaps_v4 (
  invitation_id TEXT PRIMARY KEY REFERENCES family_permissions_v3(invitation_id) ON DELETE CASCADE,
  revision INTEGER NOT NULL CHECK(revision>0),
  closed_ms INTEGER NOT NULL
);
CREATE TRIGGER IF NOT EXISTS family_changes_v4 AFTER UPDATE ON family_permissions_v3 BEGIN
  DELETE FROM family_signals_v4 WHERE invitation_id=OLD.invitation_id;
  DELETE FROM family_recaps_v4 WHERE invitation_id=OLD.invitation_id;
END;
CREATE TRIGGER IF NOT EXISTS family_withdraw_v4 AFTER UPDATE OF state ON family_invitations_v2
WHEN NEW.state <> 'active' BEGIN
  DELETE FROM family_signals_v4 WHERE invitation_id=OLD.id;
  DELETE FROM family_recaps_v4 WHERE invitation_id=OLD.id AND NEW.state<>'expired';
  INSERT OR IGNORE INTO family_recaps_v4(invitation_id,revision,closed_ms)
    SELECT g.invitation_id,g.revision,NEW.changed_ms FROM family_permissions_v3 g
    WHERE OLD.state='active' AND NEW.state='expired' AND g.invitation_id=OLD.id
      AND g.paused=0 AND g.member_ms=0 AND g.deadline_ms IS NOT NULL
      AND EXISTS(SELECT 1 FROM json_each(g.policy_json,'$.rights') r WHERE r.value='summary')
      AND (g.deadline_ms>=NEW.changed_ms OR
        -- A sweep may run after the trip cut-off (23:59:59.999 Riyadh).
        -- The reservation's own end date is checked on read.
        g.deadline_ms%86400000=75599999);
END;

-- Close before the v3 revocation trigger. No suspended, pending, ineligible
-- or cancelled link can become a recap through this path.
CREATE TRIGGER IF NOT EXISTS family_trip_finish_v4 BEFORE UPDATE OF status,completed_at ON pilgrim_trips
WHEN OLD.pilgrim_id=NEW.pilgrim_id AND OLD.status IN ('booking_confirmed','ready_to_travel','in_trip')
  AND (NEW.status='completed' OR (NEW.completed_at IS NOT NULL AND NEW.status IN ('booking_confirmed','ready_to_travel','in_trip'))) BEGIN
  UPDATE family_invitations_v2 SET state='expired',verification=NULL,
    changed_ms=CAST((julianday('now')-2440587.5)*86400000 AS INTEGER)
    WHERE booking_id=OLD.booking_id AND owner_id=OLD.pilgrim_id AND state='active'
    AND EXISTS(SELECT 1 FROM family_permissions_v3 g,json_each(g.policy_json,'$.rights') r
        WHERE g.invitation_id=family_invitations_v2.id AND g.paused=0 AND g.member_ms=0 AND r.value='summary');
END;
CREATE TRIGGER IF NOT EXISTS family_signal_stage_v4 AFTER UPDATE OF status ON pilgrim_trips
WHEN OLD.status='in_trip' AND NEW.status<>'in_trip' BEGIN
  DELETE FROM family_signals_v4 WHERE invitation_id IN (
    SELECT id FROM family_invitations_v2 WHERE booking_id=OLD.booking_id);
END;
CREATE TRIGGER IF NOT EXISTS family_trip_cancel_v4 AFTER UPDATE OF status,pilgrim_id,completed_at ON pilgrim_trips
WHEN OLD.pilgrim_id<>NEW.pilgrim_id OR NEW.status NOT IN ('booking_confirmed','ready_to_travel','in_trip','completed')
  OR (OLD.status='completed' AND NEW.status<>'completed')
  OR (OLD.completed_at IS NOT NULL AND NEW.completed_at IS NULL AND NEW.status<>'completed') BEGIN
  UPDATE family_invitations_v2 SET state='revoked',verification=NULL
    WHERE booking_id=OLD.booking_id AND state='expired';
END;
CREATE TRIGGER IF NOT EXISTS family_trip_removed_v4 AFTER INSERT ON booking_tombstones BEGIN
  UPDATE family_invitations_v2 SET state='revoked',verification=NULL
    WHERE booking_id=NEW.booking_id AND state='expired';
END;

-- The carrier feed overwrites a leg in place. Preserve the first observation
-- of the current status and the latest verified schedule revision. Polling
-- the same data must not create a new event. No route history is stored.
CREATE TABLE IF NOT EXISTS family_flight_updates_v4 (
  booking_id TEXT NOT NULL, direction TEXT NOT NULL,
  observed_at TEXT, changed_at TEXT,
  PRIMARY KEY(booking_id,direction),
  FOREIGN KEY(booking_id,direction) REFERENCES trip_flights(booking_id,direction) ON DELETE CASCADE
);
INSERT OR IGNORE INTO family_flight_updates_v4(booking_id,direction,observed_at)
  SELECT booking_id,direction,COALESCE(NULLIF(last_checked_at,''),verified_at)
  FROM trip_flights WHERE julianday(verified_at) IS NOT NULL;
CREATE TRIGGER IF NOT EXISTS family_flight_insert_v4 AFTER INSERT ON trip_flights
WHEN julianday(NEW.verified_at) IS NOT NULL BEGIN
  INSERT OR REPLACE INTO family_flight_updates_v4(booking_id,direction,observed_at)
    VALUES(NEW.booking_id,NEW.direction,COALESCE(NULLIF(NEW.last_checked_at,''),NEW.verified_at));
END;
CREATE TRIGGER IF NOT EXISTS family_flight_edit_v4 AFTER UPDATE ON trip_flights BEGIN
  DELETE FROM family_flight_updates_v4 WHERE booking_id=OLD.booking_id AND direction=OLD.direction
    AND (julianday(NEW.verified_at) IS NULL OR OLD.booking_id<>NEW.booking_id OR OLD.direction<>NEW.direction);
  INSERT INTO family_flight_updates_v4(booking_id,direction,observed_at,changed_at)
    SELECT NEW.booking_id,NEW.direction,COALESCE(NULLIF(NEW.last_checked_at,''),NEW.verified_at),
      CASE WHEN julianday(OLD.verified_at) IS NOT NULL AND OLD.booking_id=NEW.booking_id AND OLD.direction=NEW.direction
        AND (julianday(OLD.scheduled_departure_utc)<>julianday(NEW.scheduled_departure_utc)
          OR julianday(OLD.scheduled_arrival_utc)<>julianday(NEW.scheduled_arrival_utc)
          OR replace(upper(OLD.flight_number),' ','')<>replace(upper(NEW.flight_number),' ',''))
        THEN COALESCE(NULLIF(NEW.last_checked_at,''),NEW.verified_at) END
    WHERE julianday(NEW.verified_at) IS NOT NULL
    ON CONFLICT(booking_id,direction) DO UPDATE SET
      observed_at=CASE WHEN lower(OLD.status)<>lower(NEW.status) OR
          replace(upper(OLD.flight_number),' ','')<>replace(upper(NEW.flight_number),' ','')
        THEN excluded.observed_at ELSE observed_at END,
      changed_at=COALESCE(excluded.changed_at,changed_at);
END;

-- Block 06. A grant authorizes reading. Only a separate, explicit sender
-- request starts a stream. No device or recipient shares a stream row.
CREATE TABLE IF NOT EXISTS family_streams_v6 (
  invitation_id TEXT PRIMARY KEY REFERENCES family_permissions_v3(invitation_id) ON DELETE CASCADE,
  revision INTEGER NOT NULL CHECK(revision>0),
  key_hash TEXT NOT NULL CHECK(length(key_hash)=64),
  started_ms INTEGER NOT NULL,
  requested_ms INTEGER NOT NULL,
  until_ms INTEGER NOT NULL CHECK(until_ms>started_ms AND until_ms<=started_ms+86400000)
);
CREATE INDEX IF NOT EXISTS family_streams_expire_v6 ON family_streams_v6(until_ms);
-- A cancellation can overtake a delayed start. Keep a short-lived digest,
-- never a coordinate or a usable publishing credential, for that race.
CREATE TABLE IF NOT EXISTS family_stops_v6 (
  invitation_id TEXT NOT NULL REFERENCES family_permissions_v3(invitation_id) ON DELETE CASCADE,
  revision INTEGER NOT NULL, key_hash TEXT NOT NULL CHECK(length(key_hash)=64),
  until_ms INTEGER, stopped_ms INTEGER NOT NULL, expires_ms INTEGER NOT NULL,
  PRIMARY KEY(invitation_id,revision,key_hash)
);
CREATE INDEX IF NOT EXISTS family_stops_expire_v6 ON family_stops_v6(expires_ms);
CREATE TABLE IF NOT EXISTS family_requests_v6 (
  invitation_id TEXT NOT NULL REFERENCES family_permissions_v3(invitation_id) ON DELETE CASCADE,
  revision INTEGER NOT NULL CHECK(revision>0),
  kind TEXT NOT NULL CHECK(kind IN ('refresh','checkIn')),
  at_ms INTEGER NOT NULL, expires_ms INTEGER NOT NULL CHECK(expires_ms>at_ms AND expires_ms<=at_ms+1800000),
  answered INTEGER NOT NULL DEFAULT 0 CHECK(answered IN (0,1)),
  PRIMARY KEY(invitation_id,kind)
);
CREATE INDEX IF NOT EXISTS family_requests_expire_v6 ON family_requests_v6(expires_ms);
-- One observation per allowed place. This contains no path, raw position,
-- name, or sender-entered text. Re-resolve the current itinerary on read.
CREATE TABLE IF NOT EXISTS family_arrivals_v6 (
  invitation_id TEXT NOT NULL REFERENCES family_permissions_v3(invitation_id) ON DELETE CASCADE,
  revision INTEGER NOT NULL CHECK(revision>0),
  kind TEXT NOT NULL CHECK(kind IN ('airport','city','hotel')),
  code TEXT NOT NULL, place_hash TEXT NOT NULL CHECK(length(place_hash)=64),
  at_ms INTEGER NOT NULL, expires_ms INTEGER NOT NULL CHECK(expires_ms>at_ms AND expires_ms<=at_ms+86400000),
  PRIMARY KEY(invitation_id,kind,code)
);
CREATE INDEX IF NOT EXISTS family_arrivals_expire_v6 ON family_arrivals_v6(expires_ms);

CREATE TRIGGER IF NOT EXISTS family_start_v6 AFTER INSERT ON family_streams_v6 BEGIN
  DELETE FROM family_points_v3 WHERE invitation_id=NEW.invitation_id;
  DELETE FROM family_arrivals_v6 WHERE invitation_id=NEW.invitation_id;
END;
CREATE TRIGGER IF NOT EXISTS family_stop_v6 AFTER DELETE ON family_streams_v6 BEGIN
  DELETE FROM family_points_v3 WHERE invitation_id=OLD.invitation_id;
  DELETE FROM family_arrivals_v6 WHERE invitation_id=OLD.invitation_id;
  UPDATE family_requests_v6 SET answered=1
    WHERE invitation_id=OLD.invitation_id AND kind='refresh' AND at_ms<=OLD.until_ms;
  INSERT OR IGNORE INTO family_stops_v6(invitation_id,revision,key_hash,until_ms,stopped_ms,expires_ms)
    SELECT OLD.invitation_id,OLD.revision,OLD.key_hash,OLD.until_ms,
      MIN(OLD.until_ms,CAST((julianday('now')-2440587.5)*86400000 AS INTEGER)),
      CAST((julianday('now')-2440587.5)*86400000 AS INTEGER)+86460000
    FROM family_permissions_v3 g JOIN family_invitations_v2 i ON i.id=g.invitation_id
    WHERE g.invitation_id=OLD.invitation_id AND g.revision=OLD.revision AND i.state='active';
END;
CREATE TRIGGER IF NOT EXISTS family_edit_v6 AFTER UPDATE ON family_permissions_v3 BEGIN
  DELETE FROM family_streams_v6 WHERE invitation_id=OLD.invitation_id;
  DELETE FROM family_stops_v6 WHERE invitation_id=OLD.invitation_id;
  DELETE FROM family_requests_v6 WHERE invitation_id=OLD.invitation_id;
  DELETE FROM family_arrivals_v6 WHERE invitation_id=OLD.invitation_id;
END;
CREATE TRIGGER IF NOT EXISTS family_withdraw_v6 AFTER UPDATE OF state ON family_invitations_v2
WHEN NEW.state<>'active' BEGIN
  DELETE FROM family_streams_v6 WHERE invitation_id=OLD.id;
  DELETE FROM family_stops_v6 WHERE invitation_id=OLD.id;
  DELETE FROM family_requests_v6 WHERE invitation_id=OLD.id;
  DELETE FROM family_arrivals_v6 WHERE invitation_id=OLD.id;
END;
CREATE TRIGGER IF NOT EXISTS family_stage_v6 AFTER UPDATE OF status ON pilgrim_trips
WHEN OLD.status='in_trip' AND NEW.status<>'in_trip' BEGIN
  DELETE FROM family_streams_v6 WHERE invitation_id IN (SELECT id FROM family_invitations_v2 WHERE booking_id=OLD.booking_id);
  DELETE FROM family_points_v3 WHERE invitation_id IN (SELECT id FROM family_invitations_v2 WHERE booking_id=OLD.booking_id);
  DELETE FROM family_requests_v6 WHERE invitation_id IN (SELECT id FROM family_invitations_v2 WHERE booking_id=OLD.booking_id);
  DELETE FROM family_arrivals_v6 WHERE invitation_id IN (SELECT id FROM family_invitations_v2 WHERE booking_id=OLD.booking_id);
END;
-- Acknowledgment only removes a prompt. A check-in always requires a
-- separate, voluntary signal. A queued old fix never answers a new request.
CREATE TRIGGER IF NOT EXISTS family_answer_refresh_v6 AFTER INSERT ON family_points_v3 BEGIN
  UPDATE family_requests_v6 SET answered=1
    WHERE invitation_id=NEW.invitation_id AND revision=NEW.revision AND kind='refresh' AND at_ms<=NEW.measured_ms;
END;
CREATE TRIGGER IF NOT EXISTS family_answer_signal_v6 AFTER INSERT ON family_signals_v4
WHEN NEW.kind<>'clear' BEGIN
  UPDATE family_requests_v6 SET answered=1
    WHERE invitation_id=NEW.invitation_id AND revision=NEW.revision AND kind='checkIn' AND at_ms<=NEW.at_ms;
END;
CREATE TRIGGER IF NOT EXISTS family_answer_signal_edit_v6 AFTER UPDATE ON family_signals_v4
WHEN NEW.kind<>'clear' BEGIN
  UPDATE family_requests_v6 SET answered=1
    WHERE invitation_id=NEW.invitation_id AND revision=NEW.revision AND kind='checkIn' AND at_ms<=NEW.at_ms;
END;

-- Block 07. A travelling companion is a separate relationship. These rows
-- confer no observer grants, no booking ownership and no passenger access.
CREATE TABLE IF NOT EXISTS family_rooms_v7 (
  id TEXT PRIMARY KEY,
  booking_id TEXT NOT NULL UNIQUE REFERENCES pilgrim_trips(booking_id) ON DELETE CASCADE,
  owner_id INTEGER NOT NULL REFERENCES pilgrims(id) ON DELETE CASCADE,
  until_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS family_rooms_end_v7 ON family_rooms_v7(until_ms);
CREATE TABLE IF NOT EXISTS family_members_v7 (
  id TEXT PRIMARY KEY,
  room_id TEXT NOT NULL REFERENCES family_rooms_v7(id) ON DELETE CASCADE,
  principal TEXT NOT NULL REFERENCES family_observers_v2(id) ON DELETE CASCADE,
  name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 40),
  joined_ms INTEGER NOT NULL,
  sound INTEGER NOT NULL DEFAULT 0 CHECK(sound IN (0,1)),
  UNIQUE(room_id,principal)
);
CREATE INDEX IF NOT EXISTS family_members_by_person_v7 ON family_members_v7(principal);
CREATE TABLE IF NOT EXISTS family_codes_v7 (
  code_hash TEXT PRIMARY KEY,
  room_id TEXT NOT NULL REFERENCES family_rooms_v7(id) ON DELETE CASCADE,
  expires_ms INTEGER NOT NULL,
  -- A consumed ticket is never made valid by a member leaving or being removed.
  claimed_by TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS family_one_code_v7 ON family_codes_v7(room_id) WHERE claimed_by IS NULL;
CREATE INDEX IF NOT EXISTS family_codes_end_v7 ON family_codes_v7(expires_ms);
CREATE TABLE IF NOT EXISTS family_meetings_v7 (
  room_id TEXT PRIMARY KEY REFERENCES family_rooms_v7(id) ON DELETE CASCADE,
  author TEXT NOT NULL REFERENCES family_members_v7(id) ON DELETE CASCADE,
  latitude REAL NOT NULL CHECK(latitude BETWEEN -90 AND 90),
  longitude REAL NOT NULL CHECK(longitude BETWEEN -180 AND 180),
  label TEXT NOT NULL CHECK(length(label) BETWEEN 1 AND 40),
  at_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS family_signals_v7 (
  member TEXT PRIMARY KEY REFERENCES family_members_v7(id) ON DELETE CASCADE,
  kind TEXT NOT NULL CHECK(kind IN ('help','ok','arrived','going')),
  at_ms INTEGER NOT NULL,
  expires_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS family_signals_end_v7 ON family_signals_v7(expires_ms);
-- Each stream is owned by one member. Only the selected member IDs can
-- receive it. Rejoining with a new identity never inherits prior consent.
CREATE TABLE IF NOT EXISTS family_streams_v7 (
  member TEXT PRIMARY KEY REFERENCES family_members_v7(id) ON DELETE CASCADE,
  key_hash TEXT NOT NULL UNIQUE,
  started_ms INTEGER NOT NULL,
  until_ms INTEGER NOT NULL CHECK(until_ms>started_ms AND until_ms<=started_ms+86400000)
);
CREATE INDEX IF NOT EXISTS family_streams_end_v7 ON family_streams_v7(until_ms);
CREATE TABLE IF NOT EXISTS family_audience_v7 (
  member TEXT NOT NULL REFERENCES family_streams_v7(member) ON DELETE CASCADE,
  target TEXT NOT NULL REFERENCES family_members_v7(id) ON DELETE CASCADE,
  PRIMARY KEY(member,target),
  CHECK(member<>target)
);
CREATE INDEX IF NOT EXISTS family_audience_target_v7 ON family_audience_v7(target);
CREATE TABLE IF NOT EXISTS family_points_v7 (
  member TEXT PRIMARY KEY REFERENCES family_streams_v7(member) ON DELETE CASCADE,
  latitude REAL NOT NULL CHECK(latitude BETWEEN -90 AND 90),
  longitude REAL NOT NULL CHECK(longitude BETWEEN -180 AND 180),
  accuracy_m REAL NOT NULL CHECK(accuracy_m BETWEEN 0 AND 100000),
  measured_ms INTEGER NOT NULL,
  battery INTEGER CHECK(battery BETWEEN 0 AND 100)
);
CREATE TABLE IF NOT EXISTS family_stops_v7 (
  key_hash TEXT PRIMARY KEY, expires_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS family_stops_end_v7 ON family_stops_v7(expires_ms);
CREATE TRIGGER IF NOT EXISTS family_stop_v7 AFTER DELETE ON family_streams_v7 BEGIN
  INSERT OR IGNORE INTO family_stops_v7(key_hash,expires_ms) VALUES(OLD.key_hash,OLD.until_ms+86400000);
END;
CREATE TRIGGER IF NOT EXISTS family_drop_target_v7 AFTER DELETE ON family_audience_v7
WHEN NOT EXISTS (SELECT 1 FROM family_audience_v7 WHERE member=OLD.member) BEGIN
  DELETE FROM family_streams_v7 WHERE member=OLD.member;
END;
CREATE TABLE IF NOT EXISTS family_requests_v7 (
  sender TEXT NOT NULL REFERENCES family_members_v7(id) ON DELETE CASCADE,
  target TEXT NOT NULL REFERENCES family_members_v7(id) ON DELETE CASCADE,
  kind TEXT NOT NULL CHECK(kind IN ('sound','nearby')),
  at_ms INTEGER NOT NULL,
  expires_ms INTEGER NOT NULL,
  dismissed INTEGER NOT NULL DEFAULT 0 CHECK(dismissed IN (0,1)),
  peer_hash TEXT,
  PRIMARY KEY (sender,target,kind), CHECK(sender<>target)
);
CREATE INDEX IF NOT EXISTS family_requests_end_v7 ON family_requests_v7(expires_ms);
CREATE INDEX IF NOT EXISTS family_requests_target_v7 ON family_requests_v7(target,kind,at_ms);
CREATE TABLE IF NOT EXISTS family_peers_v7 (
  sender TEXT PRIMARY KEY REFERENCES family_members_v7(id) ON DELETE CASCADE,
  target TEXT NOT NULL REFERENCES family_members_v7(id) ON DELETE CASCADE,
  payload TEXT NOT NULL CHECK(length(payload) BETWEEN 4 AND 12000),
  expires_ms INTEGER NOT NULL, CHECK(sender<>target)
);
CREATE INDEX IF NOT EXISTS family_peers_end_v7 ON family_peers_v7(expires_ms);
CREATE INDEX IF NOT EXISTS family_peers_target_v7 ON family_peers_v7(target);
CREATE TRIGGER IF NOT EXISTS family_no_sound_v7 AFTER UPDATE OF sound ON family_members_v7
WHEN NEW.sound=0 BEGIN
  DELETE FROM family_requests_v7 WHERE kind='sound' AND target=NEW.id;
END;
CREATE TRIGGER IF NOT EXISTS family_room_change_v7 AFTER UPDATE OF status,completed_at,pilgrim_id ON pilgrim_trips
WHEN OLD.pilgrim_id<>NEW.pilgrim_id OR NEW.status NOT IN ('booking_confirmed','ready_to_travel','in_trip') OR NEW.completed_at IS NOT NULL BEGIN
  DELETE FROM family_rooms_v7 WHERE booking_id=OLD.booking_id;
END;
CREATE TRIGGER IF NOT EXISTS family_room_removed_v7 AFTER INSERT ON booking_tombstones BEGIN
  DELETE FROM family_rooms_v7 WHERE booking_id=NEW.booking_id;
END;
-- A guest who signs in may already belong to some of the same rooms.
-- Keep the existing membership in a collision. Never combine consent.
CREATE TRIGGER IF NOT EXISTS family_device_upgrade_v7
BEFORE UPDATE OF observer_id,upgraded_ms ON family_devices_v2
WHEN OLD.upgraded_ms IS NULL AND NEW.upgraded_ms IS NOT NULL BEGIN
  DELETE FROM family_streams_v7 WHERE member IN (SELECT id FROM family_members_v7 WHERE principal=OLD.observer_id);
  DELETE FROM family_peers_v7 WHERE sender IN (SELECT id FROM family_members_v7 WHERE principal=OLD.observer_id)
    OR target IN (SELECT id FROM family_members_v7 WHERE principal=OLD.observer_id);
  DELETE FROM family_members_v7 WHERE principal=OLD.observer_id AND OLD.observer_id<>NEW.observer_id
    AND room_id IN (SELECT room_id FROM family_members_v7 WHERE principal=NEW.observer_id);
  UPDATE family_members_v7 SET principal=NEW.observer_id WHERE principal=OLD.observer_id;
END;

-- Block 08. A monotonic revision survives device logout, delayed registration
-- and token rotation. Only the digest of a random per-install secret is stored.
CREATE TABLE IF NOT EXISTS family_push_versions_v8 (
  installation TEXT PRIMARY KEY,
  revision INTEGER NOT NULL CHECK(revision>0),
  write_nonce TEXT NOT NULL,
  changed_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS family_push_expire_v8 ON family_push_versions_v8(changed_ms);
CREATE TABLE IF NOT EXISTS family_push_devices_v8 (
  installation TEXT PRIMARY KEY REFERENCES family_push_versions_v8(installation) ON DELETE CASCADE,
  principal TEXT NOT NULL REFERENCES family_observers_v2(id) ON DELETE CASCADE,
  account_hash TEXT REFERENCES iumrah_account_sessions(token_hash) ON DELETE CASCADE,
  guest_hash TEXT REFERENCES family_devices_v2(token_hash) ON DELETE CASCADE,
  device_token TEXT NOT NULL UNIQUE,
  environment TEXT NOT NULL CHECK(environment IN ('development','production')),
  locale TEXT NOT NULL,
  CHECK((account_hash IS NULL)<>(guest_hash IS NULL))
);
CREATE INDEX IF NOT EXISTS family_push_actor_v8 ON family_push_devices_v8(principal);
CREATE INDEX IF NOT EXISTS family_push_account_v8 ON family_push_devices_v8(account_hash);
CREATE INDEX IF NOT EXISTS family_push_guest_v8 ON family_push_devices_v8(guest_hash);
CREATE TRIGGER IF NOT EXISTS family_guest_end_v8
AFTER UPDATE OF observer_id,upgraded_ms ON family_devices_v2
WHEN NEW.upgraded_ms IS NOT NULL OR NEW.observer_id<>OLD.observer_id BEGIN
  DELETE FROM family_push_devices_v8 WHERE guest_hash=OLD.token_hash;
END;
CREATE TRIGGER IF NOT EXISTS family_session_end_v8
AFTER UPDATE OF revoked_at,pilgrim_id ON iumrah_account_sessions
WHEN NEW.revoked_at IS NOT NULL OR NEW.pilgrim_id<>OLD.pilgrim_id BEGIN
  DELETE FROM family_push_devices_v8 WHERE account_hash=OLD.token_hash;
END;

-- Per-recipient, per-installation opaque receipts. Source changes, actor
-- switches and session revocations can invalidate even already claimed rows.
CREATE TABLE IF NOT EXISTS family_push_outbox_v8 (
  event_id TEXT PRIMARY KEY,
  installation TEXT NOT NULL REFERENCES family_push_devices_v8(installation) ON DELETE CASCADE,
  sender TEXT NOT NULL REFERENCES family_members_v7(id) ON DELETE CASCADE,
  target TEXT NOT NULL REFERENCES family_members_v7(id) ON DELETE CASCADE,
  kind TEXT NOT NULL CHECK(kind IN ('askSound','askNearby','meeting','help')),
  at_ms INTEGER NOT NULL,
  expires_ms INTEGER NOT NULL,
  state TEXT NOT NULL DEFAULT 'pending' CHECK(state IN ('pending','sent','failed')),
  next_ms INTEGER NOT NULL,
  attempts INTEGER NOT NULL DEFAULT 0,
  lease TEXT,
  CHECK(sender<>target AND expires_ms>at_ms),
  UNIQUE(installation,sender,target,kind,at_ms)
);
CREATE INDEX IF NOT EXISTS family_push_ready_v8 ON family_push_outbox_v8(state,next_ms);
CREATE INDEX IF NOT EXISTS family_push_end_v8 ON family_push_outbox_v8(expires_ms);
CREATE INDEX IF NOT EXISTS family_push_sender_v8 ON family_push_outbox_v8(sender);
CREATE INDEX IF NOT EXISTS family_push_target_v8 ON family_push_outbox_v8(target);
