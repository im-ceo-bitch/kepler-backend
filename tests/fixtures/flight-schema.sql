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
CREATE TABLE aerodatabox_daily_usage(day TEXT PRIMARY KEY, requests INTEGER NOT NULL);
CREATE TABLE aerodatabox_provider_cooldown(slot TEXT PRIMARY KEY, until_ms INTEGER NOT NULL);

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
