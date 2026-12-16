-- Exact table definitions from Business bootstrap-v21.json; synthetic fixture use only.
CREATE TABLE IF NOT EXISTS staff_recovery_state (
 id INTEGER PRIMARY KEY CHECK(id=1), credential_version INTEGER NOT NULL DEFAULT 0,
 password_salt TEXT, password_hash TEXT, challenge_id TEXT, code_hash TEXT,
 expires_at INTEGER NOT NULL DEFAULT 0, attempts INTEGER NOT NULL DEFAULT 0,
 sent_at INTEGER NOT NULL DEFAULT 0, window_start INTEGER NOT NULL DEFAULT 0,
 window_count INTEGER NOT NULL DEFAULT 0
);

-- Canonical bootstrap-v21 table; local fixture only.
CREATE TABLE IF NOT EXISTS bookings (
          id TEXT PRIMARY KEY,
          access_token_hash TEXT NOT NULL,
          status TEXT NOT NULL,
          created_at TEXT NOT NULL,
          updated_at TEXT NOT NULL,
          lang TEXT NOT NULL,
          plan_id TEXT NOT NULL,
          total_cents INTEGER NOT NULL,
          per_pilgrim_cents INTEGER NOT NULL,
          traveler_count INTEGER NOT NULL,
          rooms INTEGER NOT NULL,
          origin_code TEXT NOT NULL,
          outbound_destination TEXT NOT NULL,
          return_origin TEXT NOT NULL,
          start_date TEXT NOT NULL,
          end_date TEXT NOT NULL,
          flight_name TEXT NOT NULL DEFAULT '',
          makkah_hotel TEXT NOT NULL DEFAULT '',
          madinah_hotel TEXT NOT NULL DEFAULT '',
          payload_json TEXT NOT NULL,
          confirmed_at TEXT
        , makkah_room_category TEXT, makkah_room_name TEXT, makkah_room_id TEXT);
-- Canonical booking-recovery.ts table; local fixture only.
CREATE TABLE IF NOT EXISTS booking_device_grants_v3(booking_id TEXT NOT NULL,token_hash TEXT NOT NULL PRIMARY KEY,primary_hash TEXT NOT NULL,channel TEXT NOT NULL,contact TEXT NOT NULL,created_at TEXT NOT NULL,revoked_at TEXT);
