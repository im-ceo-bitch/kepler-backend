-- Exact synthetic-fixture schema from Business bootstrap-v21.json
CREATE TABLE IF NOT EXISTS hotels (
  id TEXT PRIMARY KEY,
  slug TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL,
  city TEXT NOT NULL,
  country TEXT NOT NULL DEFAULT 'Saudi Arabia',
  stars INTEGER,
  address TEXT NOT NULL DEFAULT '',
  description TEXT NOT NULL DEFAULT '',
  latitude REAL,
  longitude REAL,
  status TEXT NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'published', 'archived')),
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
, property_type TEXT, rating REAL, rating_scale REAL, review_count INTEGER, check_in TEXT, check_out TEXT, policies_json TEXT NOT NULL DEFAULT '[]', canonical_key TEXT, google_maps_url TEXT, nearby_json TEXT NOT NULL DEFAULT '[]', facts_json TEXT NOT NULL DEFAULT '[]', fees_json TEXT NOT NULL DEFAULT '[]', services_json TEXT NOT NULL DEFAULT '[]', brand TEXT, chain_name TEXT, postal_code TEXT, highlights_json TEXT NOT NULL DEFAULT '[]', important_information_json TEXT NOT NULL DEFAULT '[]', food_json TEXT NOT NULL DEFAULT '[]', parking_transport_json TEXT NOT NULL DEFAULT '[]', accessibility_json TEXT NOT NULL DEFAULT '[]', lifecycle_state TEXT NOT NULL DEFAULT 'draft', data_quality_json TEXT NOT NULL DEFAULT '{}', last_verified_at TEXT, catalog_profile TEXT NOT NULL DEFAULT 'core-v1', source_room_count INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS hotel_rooms (
  id TEXT PRIMARY KEY,
  hotel_id TEXT NOT NULL,
  name TEXT NOT NULL,
  max_guests INTEGER,
  size_m2 REAL,
  beds TEXT,
  view TEXT,
  position INTEGER NOT NULL DEFAULT 0, description TEXT, amenities_json TEXT NOT NULL DEFAULT '[]', smoking TEXT, accessibility_json TEXT NOT NULL DEFAULT '[]', category TEXT, bathroom_json TEXT NOT NULL DEFAULT '[]',
  FOREIGN KEY (hotel_id) REFERENCES hotels(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS hotel_sources (
  id TEXT PRIMARY KEY,
  hotel_id TEXT NOT NULL,
  provider TEXT NOT NULL,
  source_url TEXT NOT NULL,
  source_name TEXT,
  address TEXT,
  description TEXT,
  stars INTEGER,
  rating REAL,
  latitude REAL,
  longitude REAL,
  images_json TEXT NOT NULL DEFAULT '[]',
  amenities_json TEXT NOT NULL DEFAULT '[]',
  room_names_json TEXT NOT NULL DEFAULT '[]',
  checked_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')), city TEXT, country TEXT, property_type TEXT, rating_scale REAL, review_count INTEGER, check_in TEXT, check_out TEXT, room_details_json TEXT NOT NULL DEFAULT '[]', policies_json TEXT NOT NULL DEFAULT '[]', provider_hotel_id TEXT, canonical_url TEXT, google_maps_url TEXT, nearby_json TEXT NOT NULL DEFAULT '[]', facts_json TEXT NOT NULL DEFAULT '[]', fees_json TEXT NOT NULL DEFAULT '[]', services_json TEXT NOT NULL DEFAULT '[]', brand TEXT, chain_name TEXT, postal_code TEXT, highlights_json TEXT NOT NULL DEFAULT '[]', important_information_json TEXT NOT NULL DEFAULT '[]', food_json TEXT NOT NULL DEFAULT '[]', parking_transport_json TEXT NOT NULL DEFAULT '[]', accessibility_json TEXT NOT NULL DEFAULT '[]', raw_identity_json TEXT NOT NULL DEFAULT '{}',
  FOREIGN KEY (hotel_id) REFERENCES hotels(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS hotel_price_cache (
  hotel_id TEXT PRIMARY KEY,
  source_id TEXT,
  provider TEXT,
  source_url TEXT,
  resolved_url TEXT,
  amount_original REAL,
  currency_original TEXT,
  price_basis TEXT CHECK (price_basis IS NULL OR price_basis IN ('nightly','stay_total')),
  nightly_price_usd REAL,
  quote_total_usd REAL,
  quote_check_in TEXT,
  quote_check_out TEXT,
  quote_nights INTEGER,
  quote_adults INTEGER,
  quote_rooms INTEGER,
  confidence REAL,
  method TEXT,
  status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','fresh','stale','failed')),
  fetched_at TEXT,
  expires_at TEXT,
  last_attempt_at TEXT,
  next_retry_at TEXT,
  last_http_status INTEGER,
  error TEXT,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')), pending_nightly_price_usd REAL, pending_seen_count INTEGER NOT NULL DEFAULT 0, pending_first_seen_at TEXT, pending_last_seen_at TEXT,
  FOREIGN KEY (hotel_id) REFERENCES hotels(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS hotel_price_overrides (
  hotel_id TEXT PRIMARY KEY,
  nightly_price_usd REAL NOT NULL CHECK (nightly_price_usd > 0),
  updated_by TEXT,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  FOREIGN KEY (hotel_id) REFERENCES hotels(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS hotel_room_categories (
  id TEXT PRIMARY KEY,
  hotel_id TEXT NOT NULL,
  category TEXT NOT NULL CHECK (category IN ('DOUBLE', 'TRIPLE', 'QUADRUPLE')),
  display_name TEXT NOT NULL,
  max_guests INTEGER NOT NULL,
  bed_configuration TEXT NOT NULL,
  position INTEGER NOT NULL,
  active INTEGER NOT NULL DEFAULT 1,
  source TEXT NOT NULL DEFAULT 'iumrah-default',
  updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  UNIQUE(hotel_id, category)
);
CREATE TABLE IF NOT EXISTS primary_hotels (
  city TEXT NOT NULL,
  star_category INTEGER NOT NULL CHECK (star_category BETWEEN 1 AND 5),
  position INTEGER NOT NULL CHECK (position BETWEEN 1 AND 3),
  hotel_id TEXT NOT NULL,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  PRIMARY KEY (city, star_category, position),
  UNIQUE (city, star_category, hotel_id),
  FOREIGN KEY (hotel_id) REFERENCES hotels(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS hotel_images (
  id TEXT PRIMARY KEY,
  hotel_id TEXT NOT NULL,
  object_key TEXT NOT NULL UNIQUE,
  source_provider TEXT,
  source_url TEXT,
  content_type TEXT NOT NULL DEFAULT 'image/jpeg',
  byte_size INTEGER NOT NULL DEFAULT 0,
  position INTEGER NOT NULL DEFAULT 0,
  is_cover INTEGER NOT NULL DEFAULT 0 CHECK (is_cover IN (0, 1)),
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')), category TEXT NOT NULL DEFAULT 'other', label TEXT, room_name TEXT, content_hash TEXT, width INTEGER, height INTEGER, original_byte_size INTEGER NOT NULL DEFAULT 0, transform_version TEXT, source_dedupe_key TEXT,
  FOREIGN KEY (hotel_id) REFERENCES hotels(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS hotel_price_sources (
  hotel_id TEXT PRIMARY KEY,
  source_id TEXT NOT NULL,
  provider TEXT NOT NULL,
  source_url TEXT NOT NULL,
  locked_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  FOREIGN KEY (hotel_id) REFERENCES hotels(id) ON DELETE CASCADE,
  FOREIGN KEY (source_id) REFERENCES hotel_sources(id) ON DELETE CASCADE
);
