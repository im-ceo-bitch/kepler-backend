-- New independent Cloudflare D1 database. NEVER run against HOTELS_DB.
CREATE TABLE IF NOT EXISTS flights (
 id TEXT PRIMARY KEY,
 flight_key TEXT NOT NULL UNIQUE,
 airline_code TEXT NOT NULL,
 flight_number TEXT NOT NULL,
 origin TEXT NOT NULL,
 destination TEXT NOT NULL,
 departure_date TEXT NOT NULL,
 departure_at TEXT,
 arrival_at TEXT,
 schedule_source TEXT,
 schedule_observed_at TEXT,
 operational_status TEXT,
 operational_observed_at TEXT,
 created_at TEXT NOT NULL,
 updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS flights_departure_idx ON flights(departure_date,airline_code,origin,destination);
CREATE TABLE IF NOT EXISTS flight_offers (
 id TEXT PRIMARY KEY,
 flight_id TEXT NOT NULL REFERENCES flights(id) ON DELETE CASCADE,
 provider TEXT NOT NULL,
 fare_brand TEXT NOT NULL DEFAULT '',
 adults INTEGER NOT NULL DEFAULT 1,
 children INTEGER NOT NULL DEFAULT 0,
 infants INTEGER NOT NULL DEFAULT 0,
 amount_minor INTEGER NOT NULL CHECK(amount_minor>0),
 currency TEXT NOT NULL,
 price_scope TEXT NOT NULL,
 checked_at TEXT NOT NULL,
 expires_at TEXT,
 baggage_checked_kg REAL,
 baggage_cabin_kg REAL,
 seats_left INTEGER,
 source_url TEXT,
 created_at TEXT NOT NULL,
 updated_at TEXT NOT NULL,
 UNIQUE(flight_id,provider,fare_brand,adults,children,infants,currency)
);
CREATE INDEX IF NOT EXISTS offers_flight_idx ON flight_offers(flight_id,checked_at DESC);
CREATE TABLE IF NOT EXISTS price_history (
 id TEXT PRIMARY KEY,
 offer_id TEXT NOT NULL REFERENCES flight_offers(id),
 amount_minor INTEGER NOT NULL,
 currency TEXT NOT NULL,
 observed_at TEXT NOT NULL,
 provider TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS price_history_offer_idx ON price_history(offer_id,observed_at DESC);
CREATE TABLE IF NOT EXISTS monitor_runs (
 id TEXT PRIMARY KEY,
 provider TEXT NOT NULL,
 checked_at TEXT NOT NULL,
 status TEXT NOT NULL,
 accepted INTEGER NOT NULL DEFAULT 0,
 unmatched INTEGER NOT NULL DEFAULT 0,
 rejected INTEGER NOT NULL DEFAULT 0,
 message TEXT
);
CREATE INDEX IF NOT EXISTS monitor_runs_idx ON monitor_runs(provider,checked_at DESC);
CREATE TABLE IF NOT EXISTS unmatched_observations (
 id TEXT PRIMARY KEY,
 provider TEXT NOT NULL,
 flight_key TEXT,
 airline_code TEXT,
 flight_number TEXT,
 origin TEXT,
 destination TEXT,
 departure_date TEXT,
 reason TEXT NOT NULL,
 observed_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS unmatched_idx ON unmatched_observations(provider,observed_at DESC);

-- Additive migration: never rename an existing table, never touch HOTELS_DB.
-- Quarantines implausible changes instead of changing a currently visible fare.
CREATE TABLE IF NOT EXISTS fare_review_queue (
  id TEXT PRIMARY KEY,
  flight_id TEXT NOT NULL REFERENCES flights(id) ON DELETE CASCADE,
  offer_id TEXT NOT NULL REFERENCES flight_offers(id) ON DELETE CASCADE,
  provider TEXT NOT NULL,
  old_amount_minor INTEGER NOT NULL,
  proposed_amount_minor INTEGER NOT NULL,
  currency TEXT NOT NULL,
  reason TEXT NOT NULL,
  observed_at TEXT NOT NULL,
  reviewed_at TEXT
);
CREATE INDEX IF NOT EXISTS fare_review_pending_idx ON fare_review_queue(reviewed_at, observed_at DESC);
CREATE INDEX IF NOT EXISTS fare_review_offer_idx ON fare_review_queue(offer_id, observed_at DESC);

-- Additive repair for /v1/monitor/tasks. Historical flight and offer IDs are untouched.
CREATE TABLE IF NOT EXISTS monitor_task_checks (
  provider TEXT NOT NULL,
  flight_id TEXT NOT NULL REFERENCES flights(id) ON DELETE CASCADE,
  last_requested_at TEXT NOT NULL,
  PRIMARY KEY(provider,flight_id)
);
CREATE INDEX IF NOT EXISTS monitor_task_dispatch_idx ON monitor_task_checks(provider,last_requested_at);

-- iumrah Flight Catalog V2. ADDITIVE ONLY: one existing flights row = one segment.
-- Run against FLIGHTS_DB ONLY after a backup and verification. Do not run on HOTELS_DB.
-- A flight is not a price; an itinerary is an ordered set of one or more flight segments.
PRAGMA foreign_keys=ON;
CREATE TABLE IF NOT EXISTS flight_itineraries (
  id TEXT PRIMARY KEY,
  itinerary_key TEXT NOT NULL UNIQUE,
  origin TEXT NOT NULL,
  destination TEXT NOT NULL,
  departure_date TEXT NOT NULL,
  segment_count INTEGER NOT NULL CHECK(segment_count >= 1),
  stop_count INTEGER NOT NULL CHECK(stop_count >= 0),
  detail_status TEXT NOT NULL DEFAULT 'needs_confirmation' CHECK(detail_status IN ('complete','needs_confirmation')),
  source TEXT NOT NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS flight_itineraries_route_idx ON flight_itineraries(origin,destination,departure_date);
CREATE TABLE IF NOT EXISTS flight_itinerary_segments (
  itinerary_id TEXT NOT NULL REFERENCES flight_itineraries(id) ON DELETE CASCADE,
  segment_order INTEGER NOT NULL CHECK(segment_order >= 0),
  flight_id TEXT NOT NULL REFERENCES flights(id) ON DELETE CASCADE,
  transfer_type TEXT NOT NULL DEFAULT 'unknown' CHECK(transfer_type IN ('through','self_transfer','unknown')),
  PRIMARY KEY(itinerary_id,segment_order)
);
CREATE INDEX IF NOT EXISTS flight_itinerary_segments_flight_idx ON flight_itinerary_segments(flight_id);
CREATE TABLE IF NOT EXISTS flight_itinerary_offers (
  itinerary_id TEXT NOT NULL REFERENCES flight_itineraries(id) ON DELETE CASCADE,
  offer_id TEXT NOT NULL REFERENCES flight_offers(id) ON DELETE CASCADE,
  PRIMARY KEY(itinerary_id,offer_id)
);
CREATE TABLE IF NOT EXISTS flight_discovery_cache (
  source TEXT NOT NULL CHECK(source IN ('aviasales_data','ignav_discovery')),
  discovery_key TEXT NOT NULL,
  origin TEXT NOT NULL,
  destination TEXT NOT NULL,
  departure_date TEXT NOT NULL,
  transfer_count INTEGER,
  raw_price_minor INTEGER,
  currency TEXT,
  observed_at TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  segment_details_complete INTEGER NOT NULL DEFAULT 0 CHECK(segment_details_complete IN (0,1)),
  linked_itinerary_id TEXT REFERENCES flight_itineraries(id) ON DELETE SET NULL,
  -- Cache records are hints, not purchasable price offers.
  PRIMARY KEY(source,discovery_key)
);
CREATE INDEX IF NOT EXISTS flight_discovery_cache_idx ON flight_discovery_cache(origin,destination,departure_date,expires_at);
CREATE TABLE IF NOT EXISTS flight_price_change_outbox (
  id TEXT PRIMARY KEY,
  offer_id TEXT NOT NULL REFERENCES flight_offers(id) ON DELETE CASCADE,
  previous_amount_minor INTEGER NOT NULL,
  new_amount_minor INTEGER NOT NULL,
  currency TEXT NOT NULL,
  source TEXT NOT NULL,
  observed_at TEXT NOT NULL,
  delivery_state TEXT NOT NULL DEFAULT 'pending' CHECK(delivery_state IN ('pending','delivered','failed','suppressed')),
  event_fingerprint TEXT NOT NULL UNIQUE
);
CREATE INDEX IF NOT EXISTS price_change_outbox_idx ON flight_price_change_outbox(delivery_state,observed_at);

-- Backfill: preserve every existing flights.id, flight_key, schedules and offers.
-- Only create a one-segment itinerary for active flights in the operating 30-day window.
INSERT OR IGNORE INTO flight_itineraries(id,itinerary_key,origin,destination,departure_date,segment_count,stop_count,detail_status,source,created_at,updated_at)
SELECT 'direct:' || f.id, 'direct:' || f.flight_key, f.origin, f.destination, f.departure_date,
  1,0,CASE WHEN f.departure_at IS NOT NULL AND f.arrival_at IS NOT NULL THEN 'complete' ELSE 'needs_confirmation' END,
  'existing_catalog', datetime('now'),datetime('now')
FROM flights f
WHERE f.departure_date BETWEEN date('now','+5 hours') AND date('now','+5 hours','+30 days');
INSERT OR IGNORE INTO flight_itinerary_segments(itinerary_id,segment_order,flight_id,transfer_type)
SELECT 'direct:' || f.id,0,f.id,'through'
FROM flights f JOIN flight_itineraries i ON i.id='direct:' || f.id;
INSERT OR IGNORE INTO flight_itinerary_offers(itinerary_id,offer_id)
SELECT 'direct:' || f.id,o.id
FROM flights f JOIN flight_itineraries i ON i.id='direct:' || f.id
JOIN flight_offers o ON o.flight_id=f.id;

-- Automatically mirror future single-flight imports without changing the existing importer.
CREATE TRIGGER IF NOT EXISTS catalog_v2_after_flight_insert
AFTER INSERT ON flights
WHEN NEW.departure_date BETWEEN date('now','+5 hours') AND date('now','+5 hours','+30 days')
BEGIN
  INSERT OR IGNORE INTO flight_itineraries(id,itinerary_key,origin,destination,departure_date,segment_count,stop_count,detail_status,source,created_at,updated_at)
  VALUES('direct:' || NEW.id,'direct:' || NEW.flight_key,NEW.origin,NEW.destination,NEW.departure_date,1,0,
    CASE WHEN NEW.departure_at IS NOT NULL AND NEW.arrival_at IS NOT NULL THEN 'complete' ELSE 'needs_confirmation' END,
    'existing_catalog',datetime('now'),datetime('now'));
  INSERT OR IGNORE INTO flight_itinerary_segments(itinerary_id,segment_order,flight_id,transfer_type)
  VALUES('direct:' || NEW.id,0,NEW.id,'through');
END;
CREATE TRIGGER IF NOT EXISTS catalog_v2_after_offer_insert
AFTER INSERT ON flight_offers
BEGIN
  INSERT OR IGNORE INTO flight_itinerary_offers(itinerary_id,offer_id)
  SELECT 'direct:' || NEW.flight_id,NEW.id
  WHERE EXISTS(SELECT 1 FROM flight_itineraries WHERE id='direct:' || NEW.flight_id);
END;
CREATE TRIGGER IF NOT EXISTS catalog_v2_after_schedule_update
AFTER UPDATE OF departure_at,arrival_at ON flights
BEGIN
  UPDATE flight_itineraries
  SET detail_status=CASE WHEN NEW.departure_at IS NOT NULL AND NEW.arrival_at IS NOT NULL THEN 'complete' ELSE 'needs_confirmation' END,
      updated_at=datetime('now')
  WHERE id='direct:' || NEW.id;
END;
CREATE TRIGGER IF NOT EXISTS catalog_v2_after_flight_delete
AFTER DELETE ON flights
BEGIN
  DELETE FROM flight_itineraries
  WHERE NOT EXISTS (SELECT 1 FROM flight_itinerary_segments s WHERE s.itinerary_id=flight_itineraries.id);
END;
-- Only data that has not reached its expiry may be presented as an Aviasales discovery hint.
CREATE VIEW IF NOT EXISTS active_flight_discoveries AS
SELECT source,discovery_key,origin,destination,departure_date,transfer_count,
       raw_price_minor,currency,observed_at,expires_at,segment_details_complete,linked_itinerary_id
FROM flight_discovery_cache
WHERE expires_at > datetime('now')
  AND departure_date >= date('now','+5 hours');

-- Unified catalog source data. Non-bookable discoveries NEVER enter flight_offers/price_history.
CREATE TABLE IF NOT EXISTS flight_discovery_details (
 source TEXT NOT NULL,
 discovery_key TEXT NOT NULL,
 route_signature TEXT,
 quality TEXT NOT NULL CHECK (quality IN ('complete','partial','unverified')),
 details_json TEXT NOT NULL,
 received_at TEXT NOT NULL,
 PRIMARY KEY(source,discovery_key),
 FOREIGN KEY(source,discovery_key) REFERENCES flight_discovery_cache(source,discovery_key) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS flight_discovery_signature_idx ON flight_discovery_details(route_signature);
CREATE TABLE IF NOT EXISTS flight_itinerary_bundle_offers (
 id TEXT PRIMARY KEY,
 itinerary_id TEXT NOT NULL REFERENCES flight_itineraries(id) ON DELETE CASCADE,
 provider TEXT NOT NULL,
 source_reference TEXT,
 fare_brand TEXT NOT NULL DEFAULT '',
 adults INTEGER NOT NULL DEFAULT 1,
 children INTEGER NOT NULL DEFAULT 0,
 infants INTEGER NOT NULL DEFAULT 0,
 amount_minor INTEGER NOT NULL CHECK(amount_minor>0),
 currency TEXT NOT NULL,
 price_scope TEXT NOT NULL,
 checked_at TEXT NOT NULL,
 expires_at TEXT,
 created_at TEXT NOT NULL,
 updated_at TEXT NOT NULL,
 UNIQUE(itinerary_id,provider,fare_brand,adults,children,infants,currency)
);
CREATE INDEX IF NOT EXISTS flight_bundle_offer_idx ON flight_itinerary_bundle_offers(itinerary_id,checked_at DESC);
CREATE TABLE IF NOT EXISTS flight_itinerary_bundle_history (
 id TEXT PRIMARY KEY,
 bundle_offer_id TEXT NOT NULL REFERENCES flight_itinerary_bundle_offers(id) ON DELETE CASCADE,
 amount_minor INTEGER NOT NULL CHECK(amount_minor>0),
 currency TEXT NOT NULL,
 observed_at TEXT NOT NULL,
 provider TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS flight_bundle_history_idx ON flight_itinerary_bundle_history(bundle_offer_id,observed_at DESC);
CREATE TABLE IF NOT EXISTS flight_monitor_attempts (
 id TEXT PRIMARY KEY,
 provider TEXT NOT NULL,
 flight_key TEXT NOT NULL,
 attempted_at TEXT NOT NULL,
 outcome TEXT NOT NULL CHECK(outcome IN ('verified','unchanged','no_fares','blocked','site_changed','failed')),
 message TEXT,
 run_id TEXT
);
CREATE INDEX IF NOT EXISTS flight_monitor_attempts_idx ON flight_monitor_attempts(provider,attempted_at DESC);
CREATE TABLE IF NOT EXISTS flight_push_delivery (
 event_id TEXT PRIMARY KEY REFERENCES flight_price_change_outbox(id) ON DELETE CASCADE,
 lease_until TEXT NOT NULL,
 attempts INTEGER NOT NULL DEFAULT 1,
 last_error TEXT,
 updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS flight_source_search_runs (
 source TEXT NOT NULL,
 search_key TEXT NOT NULL,
 searched_at TEXT NOT NULL,
 status TEXT NOT NULL,
 items_count INTEGER NOT NULL DEFAULT 0,
 message TEXT,
 PRIMARY KEY(source,search_key)
);
CREATE INDEX IF NOT EXISTS flight_source_search_runs_idx ON flight_source_search_runs(source,searched_at);
CREATE TABLE IF NOT EXISTS flight_ignav_references (
 offer_id TEXT PRIMARY KEY REFERENCES flight_offers(id) ON DELETE CASCADE,
 ignav_id TEXT NOT NULL,
 observed_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS flight_source_search_attempt_log (
 id TEXT PRIMARY KEY,
 source TEXT NOT NULL,
 search_key TEXT NOT NULL,
 attempted_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS flight_source_search_budget_idx ON flight_source_search_attempt_log(source,attempted_at);

-- Route guard for fresh DIRECT itinerary creation only. All historic IDs and rows remain untouched.
-- Connecting segment flights continue to exist in flights and flight_itinerary_segments.
DROP TRIGGER IF EXISTS catalog_v2_after_flight_insert;
CREATE TRIGGER catalog_v2_after_flight_insert
AFTER INSERT ON flights
WHEN NEW.departure_date BETWEEN date('now','+5 hours') AND date('now','+5 hours','+30 days')
 AND ((NEW.origin IN ('TAS','FEG','NMA','AZN','SKD','BHK','KSQ','TMJ','UGC') AND NEW.destination IN ('JED','MED','TIF'))
   OR (NEW.destination IN ('TAS','FEG','NMA','AZN','SKD','BHK','KSQ','TMJ','UGC') AND NEW.origin IN ('JED','MED','TIF')))
BEGIN
 INSERT OR IGNORE INTO flight_itineraries(id,itinerary_key,origin,destination,departure_date,segment_count,stop_count,detail_status,source,created_at,updated_at)
 VALUES('direct:' || NEW.id,'direct:' || NEW.flight_key,NEW.origin,NEW.destination,NEW.departure_date,1,0,
  CASE WHEN NEW.departure_at IS NOT NULL AND NEW.arrival_at IS NOT NULL THEN 'complete' ELSE 'needs_confirmation' END,
  'existing_catalog',datetime('now'),datetime('now'));
 INSERT OR IGNORE INTO flight_itinerary_segments(itinerary_id,segment_order,flight_id,transfer_type)
 VALUES('direct:' || NEW.id,0,NEW.id,'through');
END;
