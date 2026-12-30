-- Additional HOTELS_DB definitions for initializing an empty client environment.
CREATE TABLE IF NOT EXISTS aerodatabox_daily_usage (day TEXT PRIMARY KEY, requests INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS aerodatabox_provider_cooldown (slot TEXT PRIMARY KEY, until_ms INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS curated_flight_offers (
    id TEXT PRIMARY KEY,
    source_candidate_id TEXT NOT NULL,
    source_provider TEXT NOT NULL DEFAULT 'ignav',
    outbound_origin TEXT NOT NULL,
    outbound_destination TEXT NOT NULL,
    inbound_origin TEXT,
    inbound_destination TEXT,
    outbound_date TEXT NOT NULL,
    inbound_date TEXT,
    cabin_class TEXT NOT NULL DEFAULT 'economy',
    airline_codes_json TEXT NOT NULL DEFAULT '[]',
    airline_names_json TEXT NOT NULL DEFAULT '[]',
    flight_numbers_json TEXT NOT NULL DEFAULT '[]',
    itinerary_json TEXT NOT NULL,
    total_fare REAL NOT NULL,
    per_traveler_fare REAL NOT NULL,
    currency TEXT NOT NULL,
    traveler_count INTEGER NOT NULL,
    observed_at TEXT NOT NULL,
    published INTEGER NOT NULL DEFAULT 1,
    priority INTEGER NOT NULL DEFAULT 100,
    created_by TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    offer_type TEXT NOT NULL DEFAULT 'paired_one_way',
    journey_role TEXT NOT NULL DEFAULT 'complete',
    fingerprint TEXT
  );
CREATE TABLE IF NOT EXISTS flight_calendar_fares (
    calendar_key TEXT PRIMARY KEY,
    outbound_origin TEXT NOT NULL,
    outbound_destination TEXT NOT NULL,
    inbound_origin TEXT,
    inbound_destination TEXT,
    passenger_signature TEXT NOT NULL,
    cabin_class TEXT NOT NULL,
    outbound_date TEXT NOT NULL,
    inbound_date TEXT,
    min_total_fare REAL NOT NULL,
    min_per_traveler_fare REAL NOT NULL,
    currency TEXT NOT NULL,
    observed_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    delete_after TEXT NOT NULL
  );
CREATE TABLE IF NOT EXISTS flight_search_cache (
    cache_key TEXT PRIMARY KEY,
    request_json TEXT NOT NULL,
    response_json TEXT NOT NULL,
    outbound_origin TEXT NOT NULL,
    outbound_destination TEXT NOT NULL,
    outbound_date TEXT NOT NULL,
    inbound_origin TEXT,
    inbound_destination TEXT,
    inbound_date TEXT,
    passenger_signature TEXT NOT NULL,
    cabin_class TEXT NOT NULL,
    provider_observed_at TEXT NOT NULL,
    cached_at TEXT NOT NULL,
    fresh_until TEXT NOT NULL,
    delete_after TEXT NOT NULL
  );
CREATE TABLE IF NOT EXISTS flight_search_locks (
    cache_key TEXT PRIMARY KEY,
    expires_at TEXT NOT NULL
  );
CREATE TABLE IF NOT EXISTS notification_sound_preferences_v1 (
  device_token TEXT NOT NULL, app_bundle_id TEXT NOT NULL, environment TEXT NOT NULL,
  sound_mode TEXT NOT NULL CHECK(sound_mode IN ('iumrah','system')), updated_at TEXT NOT NULL,
  PRIMARY KEY(device_token,app_bundle_id,environment)
);

-- Runtime schema used to create these indexes on first flight search.
CREATE INDEX IF NOT EXISTS idx_curated_flight_route_dates
  ON curated_flight_offers(outbound_origin, outbound_destination, inbound_origin, inbound_destination, outbound_date, inbound_date, published);
CREATE INDEX IF NOT EXISTS idx_curated_flight_public_rank
  ON curated_flight_offers(published, outbound_date, priority, per_traveler_fare);
CREATE INDEX IF NOT EXISTS idx_flight_search_cache_dates
  ON flight_search_cache(outbound_date, fresh_until);
CREATE INDEX IF NOT EXISTS idx_flight_calendar_route
  ON flight_calendar_fares(outbound_origin, outbound_destination, inbound_origin, inbound_destination, passenger_signature, cabin_class, outbound_date);
