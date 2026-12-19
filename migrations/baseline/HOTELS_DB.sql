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
CREATE TABLE IF NOT EXISTS hotel_amenities (
  hotel_id TEXT NOT NULL,
  amenity TEXT NOT NULL,
  position INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (hotel_id, amenity),
  FOREIGN KEY (hotel_id) REFERENCES hotels(id) ON DELETE CASCADE
);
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
CREATE TABLE IF NOT EXISTS hotel_import_jobs (
  id TEXT PRIMARY KEY,
  hotel_id TEXT NOT NULL,
  hotel_name TEXT NOT NULL,
  source_provider TEXT,
  source_url TEXT,
  workflow_instance_id TEXT,
  status TEXT NOT NULL DEFAULT 'queued' CHECK (status IN ('queued','running','completed','failed','duplicate')),
  stage TEXT NOT NULL DEFAULT 'queued',
  progress INTEGER NOT NULL DEFAULT 0,
  total_images INTEGER NOT NULL DEFAULT 0,
  stored_images INTEGER NOT NULL DEFAULT 0,
  failed_images INTEGER NOT NULL DEFAULT 0,
  images_json TEXT NOT NULL DEFAULT '[]',
  publish_when_complete INTEGER NOT NULL DEFAULT 0 CHECK (publish_when_complete IN (0,1)),
  error TEXT,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  started_at TEXT,
  completed_at TEXT,
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')), idempotency_key TEXT, hotel_snapshot_json TEXT NOT NULL DEFAULT '{}', snapshot_hash TEXT, retry_count INTEGER NOT NULL DEFAULT 0, possible_duplicate_json TEXT, current_image INTEGER NOT NULL DEFAULT 0, current_image_label TEXT, warning TEXT, compression_mode TEXT, heartbeat_at TEXT, cancel_requested_at TEXT, last_error_code TEXT,
  FOREIGN KEY (hotel_id) REFERENCES hotels(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS hotel_translations (
  hotel_id TEXT NOT NULL,
  locale TEXT NOT NULL,
  source_hash TEXT NOT NULL,
  payload_json TEXT NOT NULL,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  PRIMARY KEY (hotel_id, locale),
  FOREIGN KEY (hotel_id) REFERENCES hotels(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS business_chat_threads (
  booking_id TEXT PRIMARY KEY,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  last_message_at TEXT,
  last_message_preview TEXT NOT NULL DEFAULT '',
  last_sender_type TEXT,
  unread_for_staff INTEGER NOT NULL DEFAULT 0 CHECK (unread_for_staff IN (0,1))
);
CREATE TABLE IF NOT EXISTS business_chat_messages (
  id TEXT PRIMARY KEY,
  booking_id TEXT NOT NULL,
  sender_type TEXT NOT NULL CHECK (sender_type IN ('staff','client','system')),
  sender_name TEXT,
  body TEXT NOT NULL,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  read_by_staff INTEGER NOT NULL DEFAULT 1 CHECK (read_by_staff IN (0,1)),
  client_message_id TEXT, message_type TEXT NOT NULL DEFAULT 'text', attachment_id TEXT,
  FOREIGN KEY (booking_id) REFERENCES business_chat_threads(booking_id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS business_push_devices (
  device_token TEXT PRIMARY KEY,
  staff_login TEXT,
  platform TEXT NOT NULL DEFAULT 'ios',
  environment TEXT NOT NULL DEFAULT 'production',
  app_bundle_id TEXT NOT NULL DEFAULT 'com.iumrah.root',
  enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)),
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  last_success_at TEXT,
  last_error TEXT
, installation_id TEXT);
CREATE TABLE IF NOT EXISTS team_members (
  id TEXT PRIMARY KEY,
  staff_login TEXT,
  first_name TEXT NOT NULL DEFAULT '',
  last_name TEXT NOT NULL DEFAULT '',
  role_kind TEXT NOT NULL DEFAULT 'guide' CHECK (role_kind IN ('owner','guide','manager','operations')),
  role_title TEXT NOT NULL DEFAULT '',
  phone_uz TEXT NOT NULL DEFAULT '',
  phone_sa TEXT NOT NULL DEFAULT '',
  telegram TEXT NOT NULL DEFAULT '',
  whatsapp TEXT NOT NULL DEFAULT '',
  instagram TEXT NOT NULL DEFAULT '',
  bio TEXT NOT NULL DEFAULT '',
  public_slug TEXT NOT NULL UNIQUE,
  public_visible INTEGER NOT NULL DEFAULT 1 CHECK (public_visible IN (0,1)),
  active INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0,1)),
  is_owner INTEGER NOT NULL DEFAULT 0 CHECK (is_owner IN (0,1)),
  sort_order INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
, photo_object_key TEXT, photo_content_type TEXT);
CREATE TABLE IF NOT EXISTS booking_status_history (
  id TEXT PRIMARY KEY,
  booking_id TEXT NOT NULL,
  old_status TEXT,
  new_status TEXT NOT NULL,
  changed_by TEXT,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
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
CREATE TABLE IF NOT EXISTS business_chat_attachments (
  id TEXT PRIMARY KEY,
  booking_id TEXT NOT NULL,
  object_key TEXT NOT NULL UNIQUE,
  content_type TEXT NOT NULL DEFAULT 'image/webp',
  byte_size INTEGER NOT NULL DEFAULT 0,
  width INTEGER,
  height INTEGER,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  FOREIGN KEY (booking_id) REFERENCES business_chat_threads(booking_id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS trip_flights (
  booking_id TEXT NOT NULL,
  direction TEXT NOT NULL CHECK (direction IN ('outbound','return')),
  flight_number TEXT NOT NULL DEFAULT '',
  call_sign TEXT NOT NULL DEFAULT '',
  airline_name TEXT NOT NULL DEFAULT '',
  airline_iata TEXT NOT NULL DEFAULT '',
  airline_icao TEXT NOT NULL DEFAULT '',
  departure_airport_iata TEXT NOT NULL DEFAULT '',
  departure_airport_icao TEXT NOT NULL DEFAULT '',
  departure_airport_name TEXT NOT NULL DEFAULT '',
  arrival_airport_iata TEXT NOT NULL DEFAULT '',
  arrival_airport_icao TEXT NOT NULL DEFAULT '',
  arrival_airport_name TEXT NOT NULL DEFAULT '',
  scheduled_departure_local TEXT NOT NULL DEFAULT '',
  scheduled_departure_utc TEXT NOT NULL DEFAULT '',
  scheduled_arrival_local TEXT NOT NULL DEFAULT '',
  scheduled_arrival_utc TEXT NOT NULL DEFAULT '',
  departure_terminal TEXT NOT NULL DEFAULT '',
  arrival_terminal TEXT NOT NULL DEFAULT '',
  departure_gate TEXT NOT NULL DEFAULT '',
  arrival_gate TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL DEFAULT '',
  verification_provider TEXT NOT NULL DEFAULT 'aerodatabox',
  verification_key TEXT NOT NULL DEFAULT '',
  verified_at TEXT,
  last_checked_at TEXT,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  PRIMARY KEY (booking_id, direction)
);
CREATE TABLE IF NOT EXISTS flight_verification_cache (
  cache_key TEXT PRIMARY KEY,
  flight_number TEXT NOT NULL,
  date_local TEXT NOT NULL,
  candidates_json TEXT NOT NULL DEFAULT '[]',
  checked_at TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  provider TEXT NOT NULL DEFAULT 'aerodatabox'
);
CREATE TABLE IF NOT EXISTS trip_assignments (
  booking_id TEXT PRIMARY KEY,
  makkah_hotel_id TEXT,
  madinah_hotel_id TEXT,
  guide_team_member_id TEXT,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  FOREIGN KEY (makkah_hotel_id) REFERENCES hotels(id) ON DELETE SET NULL,
  FOREIGN KEY (madinah_hotel_id) REFERENCES hotels(id) ON DELETE SET NULL,
  FOREIGN KEY (guide_team_member_id) REFERENCES team_members(id) ON DELETE SET NULL
);
CREATE TABLE IF NOT EXISTS operation_notification_receipts (
  event_key TEXT PRIMARY KEY,
  booking_id TEXT NOT NULL,
  event_type TEXT NOT NULL,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE TABLE IF NOT EXISTS "client_push_subscriptions" (
  device_token TEXT NOT NULL,
  booking_id TEXT NOT NULL,
  environment TEXT NOT NULL DEFAULT 'production' CHECK (environment IN ('production','development')),
  app_bundle_id TEXT NOT NULL DEFAULT 'com.iumrah.app',
  locale TEXT NOT NULL DEFAULT 'ru',
  enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)),
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  last_success_at TEXT,
  last_error TEXT,
  PRIMARY KEY (device_token, booking_id)
);
CREATE TABLE IF NOT EXISTS "pilgrims" (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  first_name TEXT NOT NULL DEFAULT '',
  last_name TEXT NOT NULL DEFAULT '',
  display_name TEXT NOT NULL DEFAULT '',
  phone TEXT NOT NULL DEFAULT '',
  email TEXT NOT NULL DEFAULT '',
  telegram TEXT NOT NULL DEFAULT '',
  whatsapp TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  last_trip_at TEXT,
  total_trips INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS "pilgrim_trips" (
  id TEXT PRIMARY KEY,
  booking_id TEXT NOT NULL UNIQUE,
  pilgrim_id INTEGER NOT NULL,
  status TEXT NOT NULL DEFAULT 'availability_check' CHECK (status IN (
    'availability_check','payment_pending','booking_confirmed',
    'ready_to_travel','in_trip','completed','cancelled'
  )),
  payment_status TEXT NOT NULL DEFAULT '',
  confirmation_number TEXT NOT NULL DEFAULT '',
  internal_notes TEXT NOT NULL DEFAULT '',
  start_date TEXT,
  end_date TEXT,
  booking_snapshot_json TEXT NOT NULL DEFAULT '{}',
  pricing_snapshot_json TEXT NOT NULL DEFAULT '{}',
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  completed_at TEXT, booking_number INTEGER, availability_started_at TEXT, availability_deadline_at TEXT, price_lock_started_at TEXT, price_lock_expires_at TEXT, payment_received_at TEXT, payment_confirmation_deadline_at TEXT, documents_started_at TEXT, documents_deadline_at TEXT,
  FOREIGN KEY (pilgrim_id) REFERENCES "pilgrims"(id) ON DELETE RESTRICT
);
CREATE TABLE IF NOT EXISTS booking_tombstones (
  booking_id TEXT PRIMARY KEY,
  deleted_by TEXT,
  deleted_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE TABLE IF NOT EXISTS iumrah_accounts (
  pilgrim_id INTEGER PRIMARY KEY,
  password_salt TEXT NOT NULL,
  password_hash TEXT NOT NULL,
  password_iterations INTEGER NOT NULL DEFAULT 100000,
  activated_at TEXT NOT NULL,
  password_updated_at TEXT NOT NULL,
  failed_attempts INTEGER NOT NULL DEFAULT 0,
  locked_until TEXT,
  last_login_at TEXT,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS iumrah_account_sessions (
  token_hash TEXT PRIMARY KEY,
  pilgrim_id INTEGER NOT NULL,
  created_at TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  last_used_at TEXT NOT NULL,
  revoked_at TEXT,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS booking_travelers (
  id TEXT PRIMARY KEY,
  booking_id TEXT NOT NULL,
  position INTEGER NOT NULL,
  traveler_type TEXT NOT NULL DEFAULT 'adult' CHECK (traveler_type IN ('adult','child','infant')),
  first_name TEXT NOT NULL DEFAULT '',
  middle_name TEXT NOT NULL DEFAULT '',
  last_name TEXT NOT NULL DEFAULT '',
  gender TEXT NOT NULL DEFAULT '',
  date_of_birth TEXT NOT NULL DEFAULT '',
  place_of_birth TEXT NOT NULL DEFAULT '',
  nationality TEXT NOT NULL DEFAULT '',
  residence_country TEXT NOT NULL DEFAULT '',
  passport_number TEXT NOT NULL DEFAULT '',
  passport_issue_date TEXT NOT NULL DEFAULT '',
  passport_expiry_date TEXT NOT NULL DEFAULT '',
  passport_issuing_country TEXT NOT NULL DEFAULT '',
  phone TEXT NOT NULL DEFAULT '',
  email TEXT NOT NULL DEFAULT '',
  emergency_name TEXT NOT NULL DEFAULT '',
  emergency_phone TEXT NOT NULL DEFAULT '',
  emergency_relation TEXT NOT NULL DEFAULT '',
  passport_object_key TEXT,
  passport_content_type TEXT,
  completed INTEGER NOT NULL DEFAULT 0 CHECK (completed IN (0,1)),
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')), relationship TEXT NOT NULL DEFAULT 'other',
  UNIQUE (booking_id, position)
);
CREATE TABLE IF NOT EXISTS booking_payment_instructions (
  booking_id TEXT PRIMARY KEY,
  visa_card_number TEXT NOT NULL DEFAULT '',
  visa_holder TEXT NOT NULL DEFAULT '',
  payme_qr_object_key TEXT,
  payme_qr_content_type TEXT,
  humo_card_number TEXT NOT NULL DEFAULT '',
  humo_holder TEXT NOT NULL DEFAULT '',
  instructions TEXT NOT NULL DEFAULT '',
  updated_by TEXT,
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE TABLE IF NOT EXISTS booking_payment_receipts (
  id TEXT PRIMARY KEY,
  booking_id TEXT NOT NULL,
  payment_method TEXT NOT NULL CHECK (payment_method IN ('visa','payme','humo','other')),
  object_key TEXT NOT NULL UNIQUE,
  content_type TEXT NOT NULL,
  byte_size INTEGER NOT NULL DEFAULT 0,
  note TEXT NOT NULL DEFAULT '',
  review_status TEXT NOT NULL DEFAULT 'submitted' CHECK (review_status IN ('submitted','approved','rejected')),
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  reviewed_at TEXT,
  reviewed_by TEXT
);
CREATE TABLE IF NOT EXISTS booking_travel_documents (
  id TEXT PRIMARY KEY,
  booking_id TEXT NOT NULL,
  document_kind TEXT NOT NULL DEFAULT 'other' CHECK (document_kind IN ('visa','voucher','insurance','ticket','other')),
  title TEXT NOT NULL,
  object_key TEXT NOT NULL UNIQUE,
  content_type TEXT NOT NULL,
  byte_size INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  created_by TEXT
, booking_reference TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS booking_number_sequence (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  next_number INTEGER NOT NULL CHECK (next_number >= 1)
);
CREATE TABLE IF NOT EXISTS package_quote_audits (
  quote_id TEXT PRIMARY KEY,
  pricing_version TEXT NOT NULL DEFAULT '',
  audit_json TEXT NOT NULL,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE TABLE IF NOT EXISTS booking_itinerary_items (
  id TEXT PRIMARY KEY,
  booking_id TEXT NOT NULL,
  date_local TEXT NOT NULL,
  sort_order INTEGER NOT NULL DEFAULT 0,
  title TEXT NOT NULL,
  subtitle TEXT NOT NULL DEFAULT '',
  icon TEXT NOT NULL DEFAULT 'calendar',
  location TEXT NOT NULL DEFAULT '',
  notes TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS booking_pricing_overrides (
  booking_id TEXT PRIMARY KEY,
  currency TEXT NOT NULL DEFAULT 'USD',
  components_json TEXT NOT NULL DEFAULT '[]',
  markup_rate REAL NOT NULL DEFAULT 0.50,
  payment_fee_rate REAL NOT NULL DEFAULT 0.02,
  supplier_cost_usd REAL NOT NULL DEFAULT 0,
  markup_amount_usd REAL NOT NULL DEFAULT 0,
  subtotal_after_markup_usd REAL NOT NULL DEFAULT 0,
  payment_fee_amount_usd REAL NOT NULL DEFAULT 0,
  calculated_selling_price_usd REAL NOT NULL DEFAULT 0,
  public_price_per_pilgrim_usd REAL NOT NULL DEFAULT 0,
  public_total_usd REAL NOT NULL DEFAULT 0,
  rounding_difference_usd REAL NOT NULL DEFAULT 0,
  estimated_profit_usd REAL NOT NULL DEFAULT 0,
  traveler_count INTEGER NOT NULL DEFAULT 1,
  updated_by TEXT,
  updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS booking_esims (
  id TEXT PRIMARY KEY,
  booking_id TEXT NOT NULL,
  traveler_position INTEGER,
  label TEXT NOT NULL DEFAULT 'Saudi Arabia eSIM',
  provider TEXT NOT NULL DEFAULT 'esim_access',
  provider_esim_id TEXT,
  iccid TEXT NOT NULL DEFAULT '',
  plan_name TEXT NOT NULL DEFAULT '',
  country_code TEXT NOT NULL DEFAULT 'SA',
  total_mb REAL NOT NULL DEFAULT 0,
  used_mb REAL NOT NULL DEFAULT 0,
  remaining_mb REAL NOT NULL DEFAULT 0,
  validity_days INTEGER,
  status TEXT NOT NULL DEFAULT 'ready',
  provider_status TEXT,
  provider_smdp_status TEXT,
  smdp_address TEXT NOT NULL DEFAULT '',
  activation_code TEXT NOT NULL DEFAULT '',
  lpa_string TEXT NOT NULL DEFAULT '',
  qr_code_url TEXT,
  activated_at TEXT,
  expires_at TEXT,
  last_usage_sync_at TEXT,
  usage_source TEXT NOT NULL DEFAULT 'pending',
  updated_by TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS business_security_devices (
  id TEXT PRIMARY KEY,
  staff_login TEXT NOT NULL,
  installation_id TEXT NOT NULL,
  installation_secret_hash TEXT NOT NULL,
  device_name TEXT NOT NULL DEFAULT '',
  device_model TEXT NOT NULL DEFAULT '',
  hardware_identifier TEXT NOT NULL DEFAULT '',
  platform TEXT NOT NULL DEFAULT 'ios',
  os_name TEXT NOT NULL DEFAULT 'iOS',
  os_version TEXT NOT NULL DEFAULT '',
  app_version TEXT NOT NULL DEFAULT '',
  app_build TEXT NOT NULL DEFAULT '',
  locale TEXT NOT NULL DEFAULT '',
  time_zone TEXT NOT NULL DEFAULT '',
  city TEXT NOT NULL DEFAULT '',
  country_code TEXT NOT NULL DEFAULT '',
  is_primary INTEGER NOT NULL DEFAULT 0 CHECK (is_primary IN (0,1)),
  trusted INTEGER NOT NULL DEFAULT 0 CHECK (trusted IN (0,1)),
  created_at TEXT NOT NULL,
  last_seen_at TEXT NOT NULL,
  approved_at TEXT,
  approved_by_device_id TEXT,
  revoked_at TEXT,
  revoked_by_device_id TEXT,
  UNIQUE(staff_login, installation_id)
);
CREATE TABLE IF NOT EXISTS business_staff_sessions (
  id TEXT PRIMARY KEY,
  staff_login TEXT NOT NULL,
  device_id TEXT NOT NULL,
  token_hash TEXT NOT NULL UNIQUE,
  created_at TEXT NOT NULL,
  last_seen_at TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  revoked_at TEXT,
  revoked_by_session_id TEXT,
  revocation_reason TEXT,
  FOREIGN KEY (device_id) REFERENCES business_security_devices(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS client_notification_devices (
  installation_id TEXT PRIMARY KEY,
  device_token TEXT,
  environment TEXT NOT NULL DEFAULT 'production' CHECK (environment IN ('production','development')),
  app_bundle_id TEXT NOT NULL DEFAULT 'com.iumrah.app',
  locale TEXT NOT NULL DEFAULT 'ru',
  pilgrim_id INTEGER,
  is_authenticated INTEGER NOT NULL DEFAULT 0 CHECK (is_authenticated IN (0,1)),
  has_trip INTEGER NOT NULL DEFAULT 0 CHECK (has_trip IN (0,1)),
  enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)),
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  last_seen_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  last_success_at TEXT,
  last_error TEXT
, account_session_hash TEXT);
CREATE TABLE IF NOT EXISTS client_system_notifications (
  id TEXT PRIMARY KEY,
  title TEXT NOT NULL,
  body TEXT NOT NULL,
  target_scope TEXT NOT NULL CHECK (target_scope IN ('all','authenticated','guest','has_trip')),
  destination TEXT NOT NULL DEFAULT 'home' CHECK (destination IN ('home','hotels','bookings','care','account','booking')),
  destination_booking_id TEXT,
  created_by TEXT,
  status TEXT NOT NULL DEFAULT 'sending' CHECK (status IN ('sending','published','failed')),
  matched_devices INTEGER NOT NULL DEFAULT 0,
  push_sent_count INTEGER NOT NULL DEFAULT 0,
  push_failed_count INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL,
  sent_at TEXT,
  expires_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS client_system_notification_reads (
  notification_id TEXT NOT NULL,
  installation_id TEXT NOT NULL,
  opened_at TEXT NOT NULL,
  PRIMARY KEY (notification_id, installation_id),
  FOREIGN KEY (notification_id) REFERENCES client_system_notifications(id) ON DELETE CASCADE,
  FOREIGN KEY (installation_id) REFERENCES client_notification_devices(installation_id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS ignav_api_usage_monthly (
  period TEXT PRIMARY KEY,
  successful_requests INTEGER NOT NULL DEFAULT 0,
  first_success_at TEXT,
  last_success_at TEXT,
  updated_at TEXT NOT NULL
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
CREATE TABLE IF NOT EXISTS catalog_maintenance_tasks (
  id TEXT PRIMARY KEY,
  status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','running','completed','failed')),
  cutoff_at TEXT,
  deleted_objects INTEGER NOT NULL DEFAULT 0,
  attempt_count INTEGER NOT NULL DEFAULT 0,
  next_retry_at TEXT,
  error TEXT,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  started_at TEXT,
  completed_at TEXT,
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE TABLE IF NOT EXISTS esim_access_inventory (
  id TEXT PRIMARY KEY,
  client_request_id TEXT NOT NULL UNIQUE,
  transaction_id TEXT NOT NULL UNIQUE,
  order_no TEXT,
  esim_tran_no TEXT,
  package_code TEXT NOT NULL,
  package_name TEXT NOT NULL DEFAULT '',
  country_code TEXT NOT NULL DEFAULT '',
  price_raw REAL NOT NULL DEFAULT 0,
  currency_code TEXT NOT NULL DEFAULT 'USD',
  volume_bytes REAL NOT NULL DEFAULT 0,
  duration INTEGER,
  duration_unit TEXT,
  iccid TEXT,
  lpa_string TEXT,
  smdp_address TEXT,
  activation_code TEXT,
  qr_code_url TEXT,
  short_url TEXT,
  smdp_status TEXT,
  esim_status TEXT,
  total_volume_bytes REAL NOT NULL DEFAULT 0,
  used_volume_bytes REAL NOT NULL DEFAULT 0,
  expires_at TEXT,
  purchase_status TEXT NOT NULL DEFAULT 'pending',
  provider_payload_json TEXT,
  assigned_booking_id TEXT,
  assigned_booking_esim_id TEXT,
  assigned_traveler_position INTEGER,
  created_by TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS iumrah_security_submissions (
  id TEXT PRIMARY KEY,
  booking_id TEXT NOT NULL UNIQUE,
  pilgrim_id INTEGER,
  first_name TEXT NOT NULL DEFAULT '',
  last_name TEXT NOT NULL DEFAULT '',
  passport_number TEXT NOT NULL DEFAULT '',
  passport_last4 TEXT NOT NULL DEFAULT '',
  identity_fingerprint TEXT NOT NULL DEFAULT '',
  passport_object_key TEXT,
  passport_content_type TEXT,
  status TEXT NOT NULL DEFAULT 'draft'
    CHECK (status IN ('draft','submitted','under_review','confirmed','rejected','needs_resubmission')),
  submitted_at TEXT,
  reviewed_at TEXT,
  reviewed_by TEXT,
  review_note TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE SET NULL
);
CREATE TABLE IF NOT EXISTS iumrah_identity_confirmations (
  id TEXT PRIMARY KEY,
  booking_id TEXT NOT NULL UNIQUE,
  identity_fingerprint TEXT NOT NULL,
  first_name TEXT NOT NULL,
  last_name TEXT NOT NULL,
  passport_last4 TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'confirmed'
    CHECK (status IN ('submitted','manual_review','confirmed','rejected')),
  verification_method TEXT NOT NULL DEFAULT 'business_manual_passport_review',
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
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
CREATE TABLE IF NOT EXISTS hotel_price_overrides (
  hotel_id TEXT PRIMARY KEY,
  nightly_price_usd REAL NOT NULL CHECK (nightly_price_usd > 0),
  updated_by TEXT,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  FOREIGN KEY (hotel_id) REFERENCES hotels(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS payment_templates (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  visa_card_number TEXT NOT NULL DEFAULT '',
  visa_holder TEXT NOT NULL DEFAULT '',
  payme_qr_object_key TEXT,
  payme_qr_content_type TEXT,
  humo_card_number TEXT NOT NULL DEFAULT '',
  humo_holder TEXT NOT NULL DEFAULT '',
  instructions TEXT NOT NULL DEFAULT '',
  sort_order INTEGER NOT NULL DEFAULT 0,
  created_by TEXT,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE TABLE IF NOT EXISTS ziyarat_routes (
  id TEXT PRIMARY KEY,
  slug TEXT NOT NULL UNIQUE,
  city TEXT NOT NULL,
  country TEXT NOT NULL DEFAULT 'Saudi Arabia',
  title TEXT NOT NULL,
  subtitle TEXT,
  transport_mode TEXT NOT NULL DEFAULT 'car',
  status TEXT NOT NULL DEFAULT 'published' CHECK(status IN ('draft','published')),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS ziyarat_places (
  id TEXT PRIMARY KEY,
  route_id TEXT NOT NULL REFERENCES ziyarat_routes(id) ON DELETE CASCADE,
  slug TEXT NOT NULL UNIQUE,
  title TEXT NOT NULL,
  title_ar TEXT,
  category TEXT NOT NULL DEFAULT 'historical',
  short_description TEXT NOT NULL DEFAULT '',
  long_description TEXT NOT NULL DEFAULT '',
  interesting_facts_json TEXT NOT NULL DEFAULT '[]',
  visit_notes TEXT,
  visit_type TEXT NOT NULL DEFAULT 'stop',
  duration_minutes INTEGER NOT NULL DEFAULT 30,
  latitude REAL NOT NULL,
  longitude REAL NOT NULL,
  address TEXT,
  map_label TEXT,
  route_order INTEGER NOT NULL DEFAULT 1,
  status TEXT NOT NULL DEFAULT 'draft' CHECK(status IN ('draft','published')),
  created_by TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS ziyarat_images (
  id TEXT PRIMARY KEY,
  place_id TEXT NOT NULL REFERENCES ziyarat_places(id) ON DELETE CASCADE,
  object_key TEXT NOT NULL UNIQUE,
  content_type TEXT NOT NULL DEFAULT 'image/jpeg',
  byte_size INTEGER,
  width INTEGER,
  height INTEGER,
  position INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS ziyarat_place_translations (
  place_id TEXT NOT NULL REFERENCES ziyarat_places(id) ON DELETE CASCADE,
  locale TEXT NOT NULL CHECK(locale IN ('ru','uz','uz-cyrl','en')),
  title TEXT NOT NULL DEFAULT '',
  short_description TEXT NOT NULL DEFAULT '',
  long_description TEXT NOT NULL DEFAULT '',
  interesting_facts_json TEXT NOT NULL DEFAULT '[]',
  visit_notes TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  PRIMARY KEY(place_id, locale)
);
CREATE TABLE IF NOT EXISTS hotel_price_refresh_leases (
  hotel_id TEXT PRIMARY KEY REFERENCES hotels(id) ON DELETE CASCADE,
  token TEXT NOT NULL,
  expires_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS hotel_price_monitor_runs (
  id TEXT PRIMARY KEY,
  status TEXT NOT NULL DEFAULT 'queued' CHECK (status IN ('queued','running','completed','completed_with_errors','failed')),
  requested_by TEXT,
  total_hotels INTEGER NOT NULL DEFAULT 0,
  checked_hotels INTEGER NOT NULL DEFAULT 0,
  changed_hotels INTEGER NOT NULL DEFAULT 0,
  unchanged_hotels INTEGER NOT NULL DEFAULT 0,
  failed_hotels INTEGER NOT NULL DEFAULT 0,
  published_hotels INTEGER NOT NULL DEFAULT 0,
  workflow_instance_id TEXT,
  error TEXT,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  started_at TEXT,
  completed_at TEXT,
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE TABLE IF NOT EXISTS hotel_price_monitor_items (
  id TEXT PRIMARY KEY,
  run_id TEXT NOT NULL,
  hotel_id TEXT NOT NULL,
  hotel_name TEXT NOT NULL,
  city TEXT,
  stars INTEGER,
  provider TEXT,
  source_url TEXT,
  resolved_url TEXT,
  old_nightly_usd REAL,
  candidate_nightly_usd REAL,
  amount_original REAL,
  currency_original TEXT,
  price_basis TEXT,
  quote_total_usd REAL,
  quote_check_in TEXT,
  quote_check_out TEXT,
  quote_nights INTEGER,
  quote_adults INTEGER,
  quote_rooms INTEGER,
  confidence REAL,
  method TEXT,
  http_status INTEGER,
  status TEXT NOT NULL DEFAULT 'queued' CHECK (status IN ('queued','checking','changed','unchanged','failed','published','ignored')),
  error TEXT,
  checked_at TEXT,
  published_at TEXT,
  published_by TEXT,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  FOREIGN KEY (run_id) REFERENCES hotel_price_monitor_runs(id) ON DELETE CASCADE,
  FOREIGN KEY (hotel_id) REFERENCES hotels(id) ON DELETE CASCADE,
  UNIQUE (run_id, hotel_id)
);
CREATE TABLE IF NOT EXISTS chatgpt_access_links (
  id TEXT PRIMARY KEY,
  token_hash TEXT NOT NULL UNIQUE,
  scope TEXT NOT NULL CHECK (scope IN ('hotel_catalog','price_monitor_run')),
  run_id TEXT,
  created_by TEXT,
  expires_at TEXT NOT NULL,
  revoked_at TEXT,
  last_used_at TEXT,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  FOREIGN KEY (run_id) REFERENCES hotel_price_monitor_runs(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS business_flight_sync_feeds (
  owner_login TEXT PRIMARY KEY,
  token_hash TEXT NOT NULL UNIQUE,
  enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
  snapshot_json TEXT NOT NULL DEFAULT '{"version":1,"flights":[]}',
  flight_count INTEGER NOT NULL DEFAULT 0,
  snapshot_updated_at TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS business_hotel_sync_feeds (
  owner_login TEXT NOT NULL,
  city TEXT NOT NULL CHECK (city IN ('Makkah', 'Madinah')),
  token_hash TEXT NOT NULL UNIQUE,
  enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
  snapshot_id TEXT,
  snapshot_json TEXT NOT NULL DEFAULT '{"version":2,"hotels":[]}',
  hotel_count INTEGER NOT NULL DEFAULT 0,
  check_in TEXT,
  check_out TEXT,
  snapshot_updated_at TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  PRIMARY KEY (owner_login, city)
);
CREATE TABLE IF NOT EXISTS pending_package_pricing_reports (
  booking_id TEXT PRIMARY KEY,
  quote_id TEXT NOT NULL,
  pricing_version TEXT NOT NULL,
  pricing_snapshot_json TEXT NOT NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS business_chatgpt_hotel_access (
  id TEXT PRIMARY KEY CHECK (id = 'global'),
  enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
  updated_by TEXT,
  enabled_at TEXT,
  disabled_at TEXT,
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE TABLE IF NOT EXISTS business_chatgpt_oauth_codes (
  code_hash TEXT PRIMARY KEY,
  client_id TEXT NOT NULL,
  redirect_uri TEXT NOT NULL,
  resource TEXT NOT NULL,
  scope TEXT NOT NULL,
  code_challenge TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  used_at TEXT,
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS business_chatgpt_oauth_tokens (
  token_hash TEXT PRIMARY KEY,
  token_type TEXT NOT NULL CHECK (token_type IN ('access','refresh')),
  client_id TEXT NOT NULL,
  resource TEXT NOT NULL,
  scope TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  last_used_at TEXT,
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS business_security_login_events (
  id TEXT PRIMARY KEY,
  staff_login TEXT NOT NULL,
  session_id TEXT NOT NULL,
  device_id TEXT NOT NULL,
  device_name TEXT NOT NULL DEFAULT '',
  device_model TEXT NOT NULL DEFAULT '',
  platform TEXT NOT NULL DEFAULT 'ios',
  os_name TEXT NOT NULL DEFAULT '',
  os_version TEXT NOT NULL DEFAULT '',
  city TEXT NOT NULL DEFAULT '',
  country_code TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL,
  FOREIGN KEY (device_id) REFERENCES business_security_devices(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS intelligence_events (
  event_id TEXT PRIMARY KEY,
  visitor_id TEXT NOT NULL,
  session_id TEXT NOT NULL,
  event_name TEXT NOT NULL,
  screen TEXT NOT NULL DEFAULT '',
  element_id TEXT NOT NULL DEFAULT '',
  platform TEXT NOT NULL,
  app_version TEXT NOT NULL DEFAULT '',
  occurred_at TEXT NOT NULL,
  duration_ms INTEGER,
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS intelligence_reports (
  id TEXT PRIMARY KEY,
  report_key TEXT NOT NULL UNIQUE,
  status TEXT NOT NULL CHECK(status IN ('running','ready','no_data','failed')),
  model TEXT NOT NULL DEFAULT '',
  period_start TEXT NOT NULL,
  period_end TEXT NOT NULL,
  event_count INTEGER NOT NULL DEFAULT 0,
  report_json TEXT,
  error_code TEXT,
  created_at TEXT NOT NULL,
  completed_at TEXT
);
CREATE TABLE IF NOT EXISTS intelligence_ai_threads (
  id TEXT PRIMARY KEY, title TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS intelligence_ai_messages (
  id TEXT PRIMARY KEY, thread_id TEXT NOT NULL, role TEXT NOT NULL CHECK(role IN ('user','assistant')),
  content TEXT NOT NULL, created_at TEXT NOT NULL,
  FOREIGN KEY(thread_id) REFERENCES intelligence_ai_threads(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS intelligence_ai_usage (day TEXT PRIMARY KEY, requests INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS iumrah_client_account_phones (
  pilgrim_id INTEGER PRIMARY KEY,
  phone_normalized TEXT NOT NULL UNIQUE,
  phone_display TEXT NOT NULL,
  verified_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS "iumrah_client_sms_challenges" (
  id TEXT PRIMARY KEY,
  purpose TEXT NOT NULL CHECK (purpose IN ('verify_phone','activate_account','login_phone','register_phone')),
  pilgrim_id INTEGER NOT NULL,
  phone_normalized TEXT NOT NULL,
  phone_display TEXT NOT NULL,
  code_salt TEXT NOT NULL,
  code_hash TEXT NOT NULL,
  code_iterations INTEGER NOT NULL DEFAULT 100000,
  attempts INTEGER NOT NULL DEFAULT 0,
  max_attempts INTEGER NOT NULL DEFAULT 5,
  expires_at TEXT NOT NULL,
  created_at TEXT NOT NULL,
  consumed_at TEXT,
  request_ip_hash TEXT NOT NULL DEFAULT '',
  provider_sms_id TEXT,
  provider_request_id TEXT,
  provider_status TEXT,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS iumrah_guest_booking_phone_challenges (
  id TEXT PRIMARY KEY,
  phone TEXT NOT NULL,
  salt TEXT NOT NULL,
  code_hash TEXT NOT NULL,
  created_at TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  attempts INTEGER NOT NULL DEFAULT 0,
  ip_hash TEXT NOT NULL DEFAULT '',
  verified_at TEXT,
  verification_token_hash TEXT UNIQUE,
  proof_expires_at TEXT,
  consumed_at TEXT,
  booking_id TEXT
);
CREATE TABLE IF NOT EXISTS nuitee_hotel_cache (
  key TEXT PRIMARY KEY,
  payload TEXT NOT NULL,
  updated_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL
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
CREATE TABLE IF NOT EXISTS iumrah_client_devices (
  id TEXT PRIMARY KEY,
  pilgrim_id INTEGER NOT NULL,
  installation_id TEXT NOT NULL,
  secret_hash TEXT NOT NULL,
  name TEXT NOT NULL DEFAULT 'iPhone',
  model TEXT NOT NULL DEFAULT 'iPhone',
  platform TEXT NOT NULL DEFAULT 'iOS',
  os_version TEXT NOT NULL DEFAULT '',
  app_version TEXT NOT NULL DEFAULT '',
  locale TEXT NOT NULL DEFAULT '',
  is_primary INTEGER NOT NULL DEFAULT 0 CHECK (is_primary IN (0,1)),
  created_at TEXT NOT NULL,
  first_seen_at TEXT NOT NULL,
  last_seen_at TEXT NOT NULL,
  last_city TEXT NOT NULL DEFAULT '',
  last_region TEXT NOT NULL DEFAULT '',
  last_country TEXT NOT NULL DEFAULT '',
  revoked_at TEXT,
  UNIQUE (pilgrim_id, installation_id),
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS iumrah_client_session_bindings (
  session_id TEXT PRIMARY KEY,
  token_hash TEXT NOT NULL UNIQUE,
  pilgrim_id INTEGER NOT NULL,
  device_id TEXT,
  created_at TEXT NOT NULL,
  last_seen_at TEXT NOT NULL,
  last_city TEXT NOT NULL DEFAULT '',
  last_region TEXT NOT NULL DEFAULT '',
  last_country TEXT NOT NULL DEFAULT '',
  FOREIGN KEY (token_hash) REFERENCES iumrah_account_sessions(token_hash) ON DELETE CASCADE,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE,
  FOREIGN KEY (device_id) REFERENCES iumrah_client_devices(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS iumrah_client_apple_links (
  apple_subject TEXT PRIMARY KEY,
  pilgrim_id INTEGER NOT NULL UNIQUE,
  linked_at TEXT NOT NULL,
  last_used_at TEXT NOT NULL,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS iumrah_client_apple_assertions (
  token_hash TEXT PRIMARY KEY,
  used_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS iumrah_client_google_links (
  google_subject TEXT PRIMARY KEY,
  pilgrim_id INTEGER NOT NULL UNIQUE,
  linked_at TEXT NOT NULL,
  last_used_at TEXT NOT NULL,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS iumrah_client_google_assertions (
  token_hash TEXT PRIMARY KEY,
  used_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS iumrah_client_account_emails (
  pilgrim_id INTEGER PRIMARY KEY,
  email_normalized TEXT NOT NULL UNIQUE,
  email_display TEXT NOT NULL,
  verified_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS iumrah_client_email_challenges (
  id TEXT PRIMARY KEY,
  purpose TEXT NOT NULL CHECK (purpose IN ('verify_email','reset_password')),
  pilgrim_id INTEGER,
  email_normalized TEXT NOT NULL,
  email_display TEXT NOT NULL,
  code_salt TEXT NOT NULL,
  code_hash TEXT NOT NULL,
  code_iterations INTEGER NOT NULL DEFAULT 100000,
  attempts INTEGER NOT NULL DEFAULT 0,
  max_attempts INTEGER NOT NULL DEFAULT 5,
  expires_at TEXT NOT NULL,
  created_at TEXT NOT NULL,
  consumed_at TEXT,
  request_ip_hash TEXT NOT NULL DEFAULT '',
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS iumrah_client_security_audit (
  id TEXT PRIMARY KEY,
  pilgrim_id INTEGER NOT NULL,
  event_type TEXT NOT NULL,
  actor_session_id TEXT,
  target_session_id TEXT,
  created_at TEXT NOT NULL,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS iumrah_client_security_proofs (
  id TEXT PRIMARY KEY,
  proof_hash TEXT NOT NULL UNIQUE,
  pilgrim_id INTEGER NOT NULL,
  session_id TEXT NOT NULL,
  purpose TEXT NOT NULL DEFAULT 'contact_change'
    CHECK (purpose IN ('contact_change')),
  created_at TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  consumed_at TEXT,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS iumrah_friends_gifts (
  id TEXT PRIMARY KEY,
  gift_token TEXT NOT NULL UNIQUE,
  referrer_pilgrim_id INTEGER NOT NULL,
  position INTEGER NOT NULL CHECK (position BETWEEN 1 AND 3),
  status TEXT NOT NULL DEFAULT 'available'
    CHECK (status IN ('available','redeemed')),
  redeemed_booking_id TEXT,
  created_at TEXT NOT NULL,
  redeemed_at TEXT,
  UNIQUE (referrer_pilgrim_id, position),
  FOREIGN KEY (referrer_pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS iumrah_friends_redemptions (
  id TEXT PRIMARY KEY,
  gift_id TEXT NOT NULL UNIQUE,
  gift_token TEXT NOT NULL,
  referrer_pilgrim_id INTEGER NOT NULL,
  redeemer_pilgrim_id INTEGER NOT NULL,
  booking_id TEXT NOT NULL,
  identity_fingerprint TEXT NOT NULL,
  discount_usd REAL NOT NULL DEFAULT 100,
  reward_usd REAL NOT NULL DEFAULT 100,
  status TEXT NOT NULL DEFAULT 'pending'
    CHECK (status IN ('pending','earned','cancelled')),
  reward_status TEXT NOT NULL DEFAULT 'pending'
    CHECK (reward_status IN ('pending','earned','cancelled')),
  created_at TEXT NOT NULL,
  settled_at TEXT,
  FOREIGN KEY (gift_id) REFERENCES iumrah_friends_gifts(id) ON DELETE CASCADE,
  FOREIGN KEY (referrer_pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE,
  FOREIGN KEY (redeemer_pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS iumrah_friends_credit_ledger (
  id TEXT PRIMARY KEY,
  pilgrim_id INTEGER NOT NULL,
  amount_usd REAL NOT NULL,
  source_type TEXT NOT NULL,
  source_id TEXT NOT NULL,
  booking_id TEXT,
  created_at TEXT NOT NULL,
  UNIQUE (source_type, source_id),
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS iumrah_care_package_requests (
    id TEXT PRIMARY KEY NOT NULL,
    request_type TEXT NOT NULL DEFAULT 'CARE_BUILD',
    status TEXT NOT NULL DEFAULT 'CARE_REQUEST',
    source TEXT NOT NULL DEFAULT 'ios',
    locale TEXT NOT NULL,
    contact_name TEXT NOT NULL,
    contact_phone TEXT NOT NULL,
    contact_telegram TEXT,
    account_id TEXT,
    origin_code TEXT NOT NULL,
    timing_mode TEXT NOT NULL,
    preferred_month TEXT,
    flexible_window_days INTEGER,
    exact_start_date TEXT,
    exact_end_date TEXT,
    adults INTEGER NOT NULL,
    children INTEGER NOT NULL,
    infants INTEGER NOT NULL,
    rooms INTEGER NOT NULL,
    scope TEXT NOT NULL,
    first_saudi_city TEXT,
    priority TEXT NOT NULL,
    hotel_class INTEGER NOT NULL,
    transfer_preference TEXT NOT NULL,
    direct_flights_preferred INTEGER NOT NULL DEFAULT 0,
    checked_baggage_preferred INTEGER NOT NULL DEFAULT 1,
    include_ziyarat INTEGER NOT NULL DEFAULT 1,
    include_esim INTEGER NOT NULL DEFAULT 1,
    guide_preference TEXT NOT NULL DEFAULT 'voice',
    budget_usd INTEGER,
    notes TEXT,
    payload_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    response_due_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
  );
CREATE TABLE IF NOT EXISTS iumrah_guest_booking_email_challenges (
    id TEXT PRIMARY KEY, email TEXT NOT NULL, salt TEXT NOT NULL, code_hash TEXT NOT NULL,
    created_at TEXT NOT NULL, expires_at TEXT NOT NULL, ip_hash TEXT NOT NULL DEFAULT '',
    attempts INTEGER NOT NULL DEFAULT 0, verified_at TEXT, verification_token_hash TEXT UNIQUE,
    proof_expires_at TEXT, consumed_at TEXT, booking_id TEXT
  );
CREATE TABLE IF NOT EXISTS iumrah_booking_email_subscriptions (
    booking_id TEXT PRIMARY KEY, email TEXT NOT NULL, locale TEXT NOT NULL,
    verified_at TEXT NOT NULL, last_sent_status TEXT,
    lease_token TEXT, lease_until TEXT, last_sent_at TEXT, last_error TEXT
  );
CREATE TABLE IF NOT EXISTS iumrah_referral_codes (pilgrim_id INTEGER PRIMARY KEY REFERENCES pilgrims(id) ON DELETE CASCADE, code TEXT NOT NULL UNIQUE, created_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS iumrah_referrals (invitee_id INTEGER PRIMARY KEY REFERENCES pilgrims(id) ON DELETE CASCADE, referrer_id INTEGER NOT NULL REFERENCES pilgrims(id) ON DELETE CASCADE, created_at TEXT NOT NULL, reward_usd INTEGER NOT NULL DEFAULT 100 CHECK(reward_usd > 0), CHECK(invitee_id<>referrer_id));
CREATE TABLE IF NOT EXISTS booking_sms_delivery (booking_id TEXT NOT NULL,status TEXT NOT NULL,phone TEXT NOT NULL,result TEXT NOT NULL,provider_id TEXT,updated_at TEXT NOT NULL,PRIMARY KEY(booking_id,status,phone));
CREATE TABLE IF NOT EXISTS booking_sms_jobs_v2 (booking_id TEXT NOT NULL,status TEXT NOT NULL,phone TEXT NOT NULL,message TEXT NOT NULL,request_id TEXT NOT NULL,created_at TEXT NOT NULL,next_attempt_at TEXT NOT NULL,attempts INTEGER NOT NULL DEFAULT 0,lease_until TEXT,lease_token TEXT,state TEXT NOT NULL DEFAULT 'pending',provider_id TEXT,last_error TEXT,PRIMARY KEY(booking_id,status,phone));
CREATE TABLE IF NOT EXISTS booking_initial_push_delivery (booking_id TEXT NOT NULL,device_token TEXT NOT NULL,created_at TEXT NOT NULL,result TEXT NOT NULL,PRIMARY KEY(booking_id,device_token));
CREATE TABLE IF NOT EXISTS booking_push_delivery_v3(
 id TEXT PRIMARY KEY,event_id TEXT NOT NULL,booking_id TEXT NOT NULL,event_type TEXT NOT NULL,expected_status TEXT,device_token TEXT NOT NULL,created_at TEXT NOT NULL,next_attempt_at TEXT NOT NULL,state TEXT NOT NULL,attempts INTEGER NOT NULL DEFAULT 0,lease_token TEXT,lease_until TEXT,last_error TEXT
);
CREATE INDEX IF NOT EXISTS idx_hotels_city_status ON hotels(city, status);
CREATE INDEX IF NOT EXISTS idx_hotels_updated_at ON hotels(updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_hotel_rooms_hotel ON hotel_rooms(hotel_id, position);
CREATE INDEX IF NOT EXISTS idx_hotel_sources_hotel ON hotel_sources(hotel_id, provider);
CREATE INDEX IF NOT EXISTS idx_hotel_images_hotel ON hotel_images(hotel_id, is_cover DESC, position ASC);
CREATE INDEX IF NOT EXISTS idx_hotel_images_category ON hotel_images(hotel_id, category, position);
CREATE INDEX IF NOT EXISTS idx_hotels_canonical_key ON hotels(canonical_key);
CREATE INDEX IF NOT EXISTS idx_hotel_sources_url ON hotel_sources(source_url);
CREATE INDEX IF NOT EXISTS idx_hotel_sources_provider_id ON hotel_sources(provider, provider_hotel_id);
CREATE INDEX IF NOT EXISTS idx_hotel_import_jobs_status ON hotel_import_jobs(status, updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_hotel_import_jobs_hotel ON hotel_import_jobs(hotel_id, created_at DESC);
CREATE UNIQUE INDEX IF NOT EXISTS idx_hotel_images_content_hash
  ON hotel_images(hotel_id, content_hash)
  WHERE content_hash IS NOT NULL AND content_hash != '';
CREATE INDEX IF NOT EXISTS idx_hotel_images_source_dedupe
  ON hotel_images(hotel_id, source_dedupe_key);
CREATE INDEX IF NOT EXISTS idx_hotels_identity_lookup
  ON hotels(city, name, brand);
CREATE INDEX IF NOT EXISTS idx_hotels_lifecycle
  ON hotels(lifecycle_state, updated_at DESC);
CREATE UNIQUE INDEX IF NOT EXISTS idx_hotel_import_jobs_idempotency
  ON hotel_import_jobs(idempotency_key)
  WHERE idempotency_key IS NOT NULL AND idempotency_key != '';
CREATE UNIQUE INDEX IF NOT EXISTS idx_business_chat_client_message
  ON business_chat_messages(booking_id, client_message_id)
  WHERE client_message_id IS NOT NULL AND client_message_id != '';
CREATE INDEX IF NOT EXISTS idx_business_chat_messages_booking
  ON business_chat_messages(booking_id, created_at ASC);
CREATE INDEX IF NOT EXISTS idx_business_chat_threads_updated
  ON business_chat_threads(updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_business_push_enabled
  ON business_push_devices(enabled, updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_hotel_import_jobs_heartbeat
  ON hotel_import_jobs(status, heartbeat_at);
CREATE INDEX IF NOT EXISTS idx_hotels_catalog_profile
  ON hotels(catalog_profile, status, city);
CREATE UNIQUE INDEX IF NOT EXISTS idx_team_owner_login ON team_members(staff_login) WHERE staff_login IS NOT NULL AND staff_login != '';
CREATE INDEX IF NOT EXISTS idx_team_public ON team_members(public_visible, active, sort_order, last_name, first_name);
CREATE INDEX IF NOT EXISTS idx_booking_status_history ON booking_status_history(booking_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_primary_hotels_lookup ON primary_hotels(city, star_category, position);
CREATE INDEX IF NOT EXISTS idx_chat_attachments_booking ON business_chat_attachments(booking_id, created_at ASC);
CREATE INDEX IF NOT EXISTS idx_trip_flights_number ON trip_flights(flight_number, scheduled_departure_local);
CREATE INDEX IF NOT EXISTS idx_flight_verification_expiry ON flight_verification_cache(expires_at);
CREATE INDEX IF NOT EXISTS idx_operation_notification_booking ON operation_notification_receipts(booking_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_client_push_booking
  ON client_push_subscriptions(booking_id, enabled, updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_client_push_token
  ON client_push_subscriptions(device_token, enabled);
CREATE INDEX IF NOT EXISTS idx_pilgrims_name ON pilgrims(last_name, first_name, display_name);
CREATE INDEX IF NOT EXISTS idx_pilgrims_last_trip ON pilgrims(last_trip_at DESC);
CREATE INDEX IF NOT EXISTS idx_trips_pilgrim ON pilgrim_trips(pilgrim_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_trips_status ON pilgrim_trips(status, updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_iumrah_sessions_pilgrim ON iumrah_account_sessions(pilgrim_id, expires_at DESC);
CREATE INDEX IF NOT EXISTS idx_iumrah_sessions_expiry ON iumrah_account_sessions(expires_at);
CREATE INDEX IF NOT EXISTS idx_booking_travelers_booking ON booking_travelers(booking_id, position);
CREATE INDEX IF NOT EXISTS idx_payment_receipts_booking ON booking_payment_receipts(booking_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_travel_documents_booking ON booking_travel_documents(booking_id, created_at ASC);
CREATE UNIQUE INDEX IF NOT EXISTS idx_pilgrim_trips_booking_number
ON pilgrim_trips(booking_number)
WHERE booking_number IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_package_quote_audits_created
ON package_quote_audits(created_at DESC);
CREATE INDEX IF NOT EXISTS idx_booking_itinerary_booking_date
  ON booking_itinerary_items(booking_id, date_local, sort_order);
CREATE INDEX IF NOT EXISTS idx_booking_esims_booking ON booking_esims(booking_id, traveler_position, created_at);
CREATE INDEX IF NOT EXISTS idx_booking_esims_iccid ON booking_esims(iccid);
CREATE UNIQUE INDEX IF NOT EXISTS idx_business_security_primary
  ON business_security_devices(staff_login)
  WHERE is_primary=1 AND revoked_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_business_security_devices_login
  ON business_security_devices(staff_login, revoked_at, last_seen_at DESC);
CREATE UNIQUE INDEX IF NOT EXISTS idx_business_staff_active_device
  ON business_staff_sessions(device_id)
  WHERE revoked_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_business_staff_sessions_login
  ON business_staff_sessions(staff_login, revoked_at, expires_at DESC);
CREATE INDEX IF NOT EXISTS idx_business_staff_sessions_expiry
  ON business_staff_sessions(expires_at);
CREATE INDEX IF NOT EXISTS idx_business_push_staff_installation
  ON business_push_devices(staff_login, installation_id, enabled);
CREATE UNIQUE INDEX IF NOT EXISTS idx_client_notification_device_token
  ON client_notification_devices(device_token)
  WHERE device_token IS NOT NULL AND device_token <> '';
CREATE INDEX IF NOT EXISTS idx_client_notification_audience
  ON client_notification_devices(enabled, is_authenticated, has_trip, updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_client_notification_pilgrim
  ON client_notification_devices(pilgrim_id, updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_client_system_notifications_feed
  ON client_system_notifications(status, sent_at DESC, expires_at DESC);
CREATE INDEX IF NOT EXISTS idx_hotel_price_due
  ON hotel_price_cache(status, expires_at, next_retry_at);
CREATE INDEX IF NOT EXISTS idx_hotel_price_provider
  ON hotel_price_cache(provider, fetched_at DESC);
CREATE INDEX IF NOT EXISTS idx_catalog_maintenance_due
  ON catalog_maintenance_tasks(status, next_retry_at, created_at);
CREATE UNIQUE INDEX IF NOT EXISTS idx_esim_access_inventory_order_no
  ON esim_access_inventory(order_no) WHERE order_no IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_esim_access_inventory_iccid
  ON esim_access_inventory(iccid) WHERE iccid IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_esim_access_inventory_assignment
  ON esim_access_inventory(assigned_booking_id, created_at);
CREATE INDEX IF NOT EXISTS idx_esim_access_inventory_status
  ON esim_access_inventory(purchase_status, created_at);
CREATE INDEX IF NOT EXISTS idx_iumrah_security_submission_status
ON iumrah_security_submissions(status, submitted_at DESC);
CREATE INDEX IF NOT EXISTS idx_iumrah_security_submission_identity
ON iumrah_security_submissions(identity_fingerprint, status);
CREATE INDEX IF NOT EXISTS idx_iumrah_identity_fingerprint
ON iumrah_identity_confirmations(identity_fingerprint, updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_hotel_price_pending_confirmation
  ON hotel_price_cache(pending_seen_count, pending_last_seen_at);
CREATE UNIQUE INDEX IF NOT EXISTS idx_hotel_price_sources_source
  ON hotel_price_sources(hotel_id, source_id);
CREATE INDEX IF NOT EXISTS idx_hotel_price_overrides_updated
  ON hotel_price_overrides(updated_at);
CREATE INDEX IF NOT EXISTS idx_payment_templates_sort ON payment_templates(sort_order, updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_ziyarat_routes_city_status
  ON ziyarat_routes(city, status, updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_ziyarat_places_route_order
  ON ziyarat_places(route_id, status, route_order, updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_ziyarat_images_place_position
  ON ziyarat_images(place_id, position, created_at);
CREATE INDEX IF NOT EXISTS idx_ziyarat_place_translations_locale
  ON ziyarat_place_translations(locale, place_id);
CREATE INDEX IF NOT EXISTS idx_hotel_price_monitor_runs_created
  ON hotel_price_monitor_runs(created_at DESC);
CREATE INDEX IF NOT EXISTS idx_hotel_price_monitor_items_run
  ON hotel_price_monitor_items(run_id, status, hotel_name);
CREATE INDEX IF NOT EXISTS idx_chatgpt_access_links_expiry
  ON chatgpt_access_links(expires_at);
CREATE INDEX IF NOT EXISTS idx_business_flight_sync_token
  ON business_flight_sync_feeds(token_hash, enabled);
CREATE INDEX IF NOT EXISTS idx_business_hotel_sync_token
  ON business_hotel_sync_feeds(token_hash, enabled);
CREATE INDEX IF NOT EXISTS idx_business_hotel_sync_feed_token
  ON business_hotel_sync_feeds(token_hash, enabled);
CREATE INDEX IF NOT EXISTS idx_pending_package_pricing_reports_updated_at
ON pending_package_pricing_reports(updated_at);
CREATE INDEX IF NOT EXISTS idx_business_chatgpt_oauth_codes_expiry
  ON business_chatgpt_oauth_codes(expires_at);
CREATE INDEX IF NOT EXISTS idx_business_chatgpt_oauth_tokens_expiry
  ON business_chatgpt_oauth_tokens(token_type, expires_at);
CREATE INDEX IF NOT EXISTS idx_business_security_login_events_staff
  ON business_security_login_events(staff_login, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_business_security_login_events_session
  ON business_security_login_events(session_id);
CREATE INDEX IF NOT EXISTS idx_intelligence_events_created ON intelligence_events(created_at DESC);
CREATE INDEX IF NOT EXISTS idx_intelligence_events_session ON intelligence_events(session_id, occurred_at ASC);
CREATE INDEX IF NOT EXISTS idx_intelligence_events_name_created ON intelligence_events(event_name, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_intelligence_reports_created ON intelligence_reports(created_at DESC);
CREATE INDEX IF NOT EXISTS idx_intelligence_ai_messages_thread ON intelligence_ai_messages(thread_id, created_at);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_account_phone_lookup
ON iumrah_client_account_phones(phone_normalized);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_sms_challenge_lookup
ON iumrah_client_sms_challenges(purpose, phone_normalized, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_sms_challenge_account
ON iumrah_client_sms_challenges(pilgrim_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_guest_booking_phone_rate
ON iumrah_guest_booking_phone_challenges(phone,created_at);
CREATE INDEX IF NOT EXISTS idx_guest_booking_ip_rate
ON iumrah_guest_booking_phone_challenges(ip_hash,created_at);
CREATE INDEX IF NOT EXISTS idx_nuitee_hotel_cache_expiry ON nuitee_hotel_cache(expires_at);
CREATE INDEX IF NOT EXISTS idx_hotel_room_categories_hotel
ON hotel_room_categories(hotel_id, active, position);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_devices_account
ON iumrah_client_devices(pilgrim_id, last_seen_at DESC);
CREATE UNIQUE INDEX IF NOT EXISTS idx_iumrah_client_devices_primary
ON iumrah_client_devices(pilgrim_id)
WHERE is_primary=1 AND revoked_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_iumrah_client_sessions_account
ON iumrah_client_session_bindings(pilgrim_id, last_seen_at DESC);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_apple_assertions_used
ON iumrah_client_apple_assertions(used_at);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_google_assertions_used
ON iumrah_client_google_assertions(used_at);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_account_email_lookup
ON iumrah_client_account_emails(email_normalized);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_email_challenge_lookup
ON iumrah_client_email_challenges(purpose,email_normalized,created_at DESC);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_email_challenge_account
ON iumrah_client_email_challenges(pilgrim_id,created_at DESC);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_security_audit_account
ON iumrah_client_security_audit(pilgrim_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_security_proofs_account
ON iumrah_client_security_proofs(pilgrim_id, expires_at DESC);
CREATE INDEX IF NOT EXISTS idx_iumrah_friends_gifts_owner
ON iumrah_friends_gifts(referrer_pilgrim_id, position);
CREATE INDEX IF NOT EXISTS idx_iumrah_friends_redemption_referrer
ON iumrah_friends_redemptions(referrer_pilgrim_id, reward_status, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_iumrah_friends_redemption_booking
ON iumrah_friends_redemptions(booking_id, status);
CREATE INDEX IF NOT EXISTS idx_iumrah_friends_redemption_identity
ON iumrah_friends_redemptions(identity_fingerprint, status);
CREATE INDEX IF NOT EXISTS idx_iumrah_friends_credit_owner
ON iumrah_friends_credit_ledger(pilgrim_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_iumrah_care_requests_status_due ON iumrah_care_package_requests(status,response_due_at);
CREATE INDEX IF NOT EXISTS idx_guest_booking_email_rate
    ON iumrah_guest_booking_email_challenges(email,created_at);
CREATE INDEX IF NOT EXISTS idx_iumrah_referrals_referrer ON iumrah_referrals(referrer_id,created_at);
CREATE INDEX IF NOT EXISTS idx_booking_sms_due_v2 ON booking_sms_jobs_v2(state,next_attempt_at);
CREATE INDEX IF NOT EXISTS booking_push_delivery_v3_due ON booking_push_delivery_v3(state,next_attempt_at);
CREATE INDEX IF NOT EXISTS booking_push_delivery_v3_event ON booking_push_delivery_v3(event_id);-- Original PackageEngine auxiliary schema only. CREATE IF NOT EXISTS. No data cleanup or table rebuild.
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
CREATE INDEX IF NOT EXISTS idx_primary_hotels_lookup ON primary_hotels(city, star_category, position);

-- Every login method resolves to the canonical integer pilgrims.id. The public
-- eight-digit iumrah ID is only its zero-padded presentation (for example 16 -> 00000016).
CREATE TABLE IF NOT EXISTS iumrah_client_devices (
  id TEXT PRIMARY KEY,
  pilgrim_id INTEGER NOT NULL,
  installation_id TEXT NOT NULL,
  secret_hash TEXT NOT NULL,
  name TEXT NOT NULL DEFAULT 'iPhone',
  model TEXT NOT NULL DEFAULT 'iPhone',
  platform TEXT NOT NULL DEFAULT 'iOS',
  os_version TEXT NOT NULL DEFAULT '',
  app_version TEXT NOT NULL DEFAULT '',
  locale TEXT NOT NULL DEFAULT '',
  is_primary INTEGER NOT NULL DEFAULT 0 CHECK (is_primary IN (0,1)),
  created_at TEXT NOT NULL,
  first_seen_at TEXT NOT NULL,
  last_seen_at TEXT NOT NULL,
  last_city TEXT NOT NULL DEFAULT '',
  last_region TEXT NOT NULL DEFAULT '',
  last_country TEXT NOT NULL DEFAULT '',
  revoked_at TEXT,
  UNIQUE (pilgrim_id, installation_id),
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_devices_account
ON iumrah_client_devices(pilgrim_id, last_seen_at DESC);
CREATE UNIQUE INDEX IF NOT EXISTS idx_iumrah_client_devices_primary
ON iumrah_client_devices(pilgrim_id)
WHERE is_primary=1 AND revoked_at IS NULL;

CREATE TABLE IF NOT EXISTS iumrah_client_session_bindings (
  session_id TEXT PRIMARY KEY,
  token_hash TEXT NOT NULL UNIQUE,
  pilgrim_id INTEGER NOT NULL,
  device_id TEXT,
  created_at TEXT NOT NULL,
  last_seen_at TEXT NOT NULL,
  last_city TEXT NOT NULL DEFAULT '',
  last_region TEXT NOT NULL DEFAULT '',
  last_country TEXT NOT NULL DEFAULT '',
  FOREIGN KEY (token_hash) REFERENCES iumrah_account_sessions(token_hash) ON DELETE CASCADE,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE,
  FOREIGN KEY (device_id) REFERENCES iumrah_client_devices(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_sessions_account
ON iumrah_client_session_bindings(pilgrim_id, last_seen_at DESC);

-- Apple `sub` is a unique external credential. It never replaces or duplicates
-- pilgrims.id; it only points to the same canonical iumrah account.
CREATE TABLE IF NOT EXISTS iumrah_client_apple_links (
  apple_subject TEXT PRIMARY KEY,
  pilgrim_id INTEGER NOT NULL UNIQUE,
  linked_at TEXT NOT NULL,
  last_used_at TEXT NOT NULL,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS iumrah_client_apple_assertions (
  token_hash TEXT PRIMARY KEY,
  used_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_apple_assertions_used
ON iumrah_client_apple_assertions(used_at);

-- Google `sub` follows the exact same canonical-account invariant as Apple:
-- one verified external subject can point to one pilgrim, and one pilgrim can
-- have at most one Google subject linked.
CREATE TABLE IF NOT EXISTS iumrah_client_google_links (
  google_subject TEXT PRIMARY KEY,
  pilgrim_id INTEGER NOT NULL UNIQUE,
  linked_at TEXT NOT NULL,
  last_used_at TEXT NOT NULL,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS iumrah_client_google_assertions (
  token_hash TEXT PRIMARY KEY,
  used_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_google_assertions_used
ON iumrah_client_google_assertions(used_at);

-- A verified email is an alternate credential for the same canonical pilgrim.
-- Profile email text is not trusted for login until this table contains the
-- verified, normalized address. One address and one pilgrim can each appear once.
CREATE TABLE IF NOT EXISTS iumrah_client_account_emails (
  pilgrim_id INTEGER PRIMARY KEY,
  email_normalized TEXT NOT NULL UNIQUE,
  email_display TEXT NOT NULL,
  verified_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_account_email_lookup
ON iumrah_client_account_emails(email_normalized);

CREATE TABLE IF NOT EXISTS iumrah_client_email_challenges (
  id TEXT PRIMARY KEY,
  purpose TEXT NOT NULL CHECK (purpose IN ('verify_email','reset_password')),
  pilgrim_id INTEGER,
  email_normalized TEXT NOT NULL,
  email_display TEXT NOT NULL,
  code_salt TEXT NOT NULL,
  code_hash TEXT NOT NULL,
  code_iterations INTEGER NOT NULL DEFAULT 100000,
  attempts INTEGER NOT NULL DEFAULT 0,
  max_attempts INTEGER NOT NULL DEFAULT 5,
  expires_at TEXT NOT NULL,
  created_at TEXT NOT NULL,
  consumed_at TEXT,
  request_ip_hash TEXT NOT NULL DEFAULT '',
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_email_challenge_lookup
ON iumrah_client_email_challenges(purpose,email_normalized,created_at DESC);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_email_challenge_account
ON iumrah_client_email_challenges(pilgrim_id,created_at DESC);

CREATE TABLE IF NOT EXISTS iumrah_client_security_audit (
  id TEXT PRIMARY KEY,
  pilgrim_id INTEGER NOT NULL,
  event_type TEXT NOT NULL,
  actor_session_id TEXT,
  target_session_id TEXT,
  created_at TEXT NOT NULL,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_security_audit_account
ON iumrah_client_security_audit(pilgrim_id, created_at DESC);


-- Short-lived proof issued only after the current account owner re-authenticates.
-- Sensitive contact replacement must present this proof in addition to the
-- ordinary bearer/device session so UI-only checks can never be bypassed.
CREATE TABLE IF NOT EXISTS iumrah_client_security_proofs (
  id TEXT PRIMARY KEY,
  proof_hash TEXT NOT NULL UNIQUE,
  pilgrim_id INTEGER NOT NULL,
  session_id TEXT NOT NULL,
  purpose TEXT NOT NULL DEFAULT 'contact_change'
    CHECK (purpose IN ('contact_change')),
  created_at TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  consumed_at TEXT,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_security_proofs_account
ON iumrah_client_security_proofs(pilgrim_id, expires_at DESC);

-- iumrah Security final identity registry. PackageEngine never accepts KYC
-- self-confirmation: only iumrah Business manual approval writes a confirmed row.
-- Only masked passport metadata and the deterministic anti-fraud fingerprint live here.
CREATE TABLE IF NOT EXISTS iumrah_identity_confirmations (
  id TEXT PRIMARY KEY,
  booking_id TEXT NOT NULL UNIQUE,
  identity_fingerprint TEXT NOT NULL,
  first_name TEXT NOT NULL,
  last_name TEXT NOT NULL,
  passport_last4 TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'submitted'
    CHECK (status IN ('submitted','manual_review','confirmed','rejected')),
  verification_method TEXT NOT NULL DEFAULT 'business_manual_passport_review',
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_iumrah_identity_fingerprint
ON iumrah_identity_confirmations(identity_fingerprint, updated_at DESC);

-- iumrah Friends: every canonical iumrah account receives three $100 gifts.
-- Gift redemptions are bound to the booking holder's Security Confirmation
-- fingerprint so one identity cannot repeatedly claim first-booking benefits.
CREATE TABLE IF NOT EXISTS iumrah_friends_gifts (
  id TEXT PRIMARY KEY,
  gift_token TEXT NOT NULL UNIQUE,
  referrer_pilgrim_id INTEGER NOT NULL,
  position INTEGER NOT NULL CHECK (position BETWEEN 1 AND 3),
  status TEXT NOT NULL DEFAULT 'available'
    CHECK (status IN ('available','redeemed')),
  redeemed_booking_id TEXT,
  created_at TEXT NOT NULL,
  redeemed_at TEXT,
  UNIQUE (referrer_pilgrim_id, position),
  FOREIGN KEY (referrer_pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_iumrah_friends_gifts_owner
ON iumrah_friends_gifts(referrer_pilgrim_id, position);

CREATE TABLE IF NOT EXISTS iumrah_friends_redemptions (
  id TEXT PRIMARY KEY,
  gift_id TEXT NOT NULL UNIQUE,
  gift_token TEXT NOT NULL,
  referrer_pilgrim_id INTEGER NOT NULL,
  redeemer_pilgrim_id INTEGER NOT NULL,
  booking_id TEXT NOT NULL,
  identity_fingerprint TEXT NOT NULL,
  discount_usd REAL NOT NULL DEFAULT 100,
  reward_usd REAL NOT NULL DEFAULT 100,
  status TEXT NOT NULL DEFAULT 'pending'
    CHECK (status IN ('pending','earned','cancelled')),
  reward_status TEXT NOT NULL DEFAULT 'pending'
    CHECK (reward_status IN ('pending','earned','cancelled')),
  created_at TEXT NOT NULL,
  settled_at TEXT,
  FOREIGN KEY (gift_id) REFERENCES iumrah_friends_gifts(id) ON DELETE CASCADE,
  FOREIGN KEY (referrer_pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE,
  FOREIGN KEY (redeemer_pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_iumrah_friends_redemption_referrer
ON iumrah_friends_redemptions(referrer_pilgrim_id, reward_status, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_iumrah_friends_redemption_booking
ON iumrah_friends_redemptions(booking_id, status);
CREATE INDEX IF NOT EXISTS idx_iumrah_friends_redemption_identity
ON iumrah_friends_redemptions(identity_fingerprint, status);

-- Positive rows are earned iumrah Credit; negative rows are credit used on a
-- future booking. The ledger is append-only so referral value remains auditable.
CREATE TABLE IF NOT EXISTS iumrah_friends_credit_ledger (
  id TEXT PRIMARY KEY,
  pilgrim_id INTEGER NOT NULL,
  amount_usd REAL NOT NULL,
  source_type TEXT NOT NULL,
  source_id TEXT NOT NULL,
  booking_id TEXT,
  created_at TEXT NOT NULL,
  UNIQUE (source_type, source_id),
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_iumrah_friends_credit_owner
ON iumrah_friends_credit_ledger(pilgrim_id, created_at DESC);

CREATE TABLE IF NOT EXISTS iumrah_client_account_phones (
  pilgrim_id INTEGER PRIMARY KEY,
  phone_normalized TEXT NOT NULL UNIQUE,
  phone_display TEXT NOT NULL,
  verified_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_account_phone_lookup
ON iumrah_client_account_phones(phone_normalized);


CREATE TABLE IF NOT EXISTS iumrah_client_sms_challenges (
  id TEXT PRIMARY KEY,
  purpose TEXT NOT NULL CHECK (purpose IN ('verify_phone','activate_account','login_phone','register_phone')),
  pilgrim_id INTEGER NOT NULL,
  phone_normalized TEXT NOT NULL,
  phone_display TEXT NOT NULL,
  code_salt TEXT NOT NULL,
  code_hash TEXT NOT NULL,
  code_iterations INTEGER NOT NULL DEFAULT 100000,
  attempts INTEGER NOT NULL DEFAULT 0,
  max_attempts INTEGER NOT NULL DEFAULT 5,
  expires_at TEXT NOT NULL,
  created_at TEXT NOT NULL,
  consumed_at TEXT,
  request_ip_hash TEXT NOT NULL DEFAULT '',
  provider_sms_id TEXT,
  provider_request_id TEXT,
  provider_status TEXT,
  FOREIGN KEY (pilgrim_id) REFERENCES pilgrims(id) ON DELETE CASCADE
);


CREATE INDEX IF NOT EXISTS idx_iumrah_client_sms_challenge_lookup
ON iumrah_client_sms_challenges(purpose, phone_normalized, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_iumrah_client_sms_challenge_account
ON iumrah_client_sms_challenges(pilgrim_id, created_at DESC);

-- Guest booking SMS verification is independent of account registration/login.
-- Additively created on the already-existing deployment migration path.
CREATE TABLE IF NOT EXISTS iumrah_guest_booking_phone_challenges (
  id TEXT PRIMARY KEY,
  phone TEXT NOT NULL,
  salt TEXT NOT NULL,
  code_hash TEXT NOT NULL,
  created_at TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  attempts INTEGER NOT NULL DEFAULT 0,
  ip_hash TEXT NOT NULL DEFAULT '',
  verified_at TEXT,
  verification_token_hash TEXT UNIQUE,
  proof_expires_at TEXT,
  consumed_at TEXT,
  booking_id TEXT
);
CREATE INDEX IF NOT EXISTS idx_guest_booking_phone_rate
ON iumrah_guest_booking_phone_challenges(phone,created_at);
CREATE INDEX IF NOT EXISTS idx_guest_booking_ip_rate
ON iumrah_guest_booking_phone_challenges(ip_hash,created_at);

-- Nuitee Hotels V1; kept isolated from the existing manual hotel inventory.
CREATE TABLE IF NOT EXISTS nuitee_hotel_cache (
  key TEXT PRIMARY KEY,
  payload TEXT NOT NULL,
  updated_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_nuitee_hotel_cache_expiry ON nuitee_hotel_cache(expires_at);
-- iumrah Intelligence: pseudonymous product analytics and aggregate Gemini reports.
-- No names, passports, messages, payment data or arbitrary event properties.
CREATE TABLE IF NOT EXISTS intelligence_events (
  event_id TEXT PRIMARY KEY,
  visitor_id TEXT NOT NULL,
  session_id TEXT NOT NULL,
  event_name TEXT NOT NULL,
  screen TEXT NOT NULL DEFAULT '',
  element_id TEXT NOT NULL DEFAULT '',
  platform TEXT NOT NULL,
  app_version TEXT NOT NULL DEFAULT '',
  occurred_at TEXT NOT NULL,
  duration_ms INTEGER,
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_intelligence_events_created ON intelligence_events(created_at DESC);
CREATE INDEX IF NOT EXISTS idx_intelligence_events_session ON intelligence_events(session_id, occurred_at ASC);
CREATE INDEX IF NOT EXISTS idx_intelligence_events_name_created ON intelligence_events(event_name, created_at DESC);

CREATE TABLE IF NOT EXISTS intelligence_reports (
  id TEXT PRIMARY KEY,
  report_key TEXT NOT NULL UNIQUE,
  status TEXT NOT NULL CHECK(status IN ('running','ready','no_data','failed')),
  model TEXT NOT NULL DEFAULT '',
  period_start TEXT NOT NULL,
  period_end TEXT NOT NULL,
  event_count INTEGER NOT NULL DEFAULT 0,
  report_json TEXT,
  error_code TEXT,
  created_at TEXT NOT NULL,
  completed_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_intelligence_reports_created ON intelligence_reports(created_at DESC);

-- Additive AI-chat tables are kept in the existing migration entrypoint
-- because the permanent deploy workflow executes this file every time.
-- Read-only analyst chat: only superadmin; stored on existing HOTELS_DB.
CREATE TABLE IF NOT EXISTS intelligence_ai_threads (
  id TEXT PRIMARY KEY, title TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS intelligence_ai_messages (
  id TEXT PRIMARY KEY, thread_id TEXT NOT NULL, role TEXT NOT NULL CHECK(role IN ('user','assistant')),
  content TEXT NOT NULL, created_at TEXT NOT NULL,
  FOREIGN KEY(thread_id) REFERENCES intelligence_ai_threads(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_intelligence_ai_messages_thread ON intelligence_ai_messages(thread_id, created_at);

-- Free-tier safety: total chat requests per UTC day (independent of thread).
CREATE TABLE IF NOT EXISTS intelligence_ai_usage (day TEXT PRIMARY KEY, requests INTEGER NOT NULL DEFAULT 0);

-- Booking Experience 3.0 Foundation 1B: additive, repeatable, existing booking data untouched.
CREATE TABLE IF NOT EXISTS booking_receipt_reviews_v3 (
  receipt_id TEXT PRIMARY KEY, booking_id TEXT NOT NULL,
  amount_cents INTEGER NOT NULL CHECK(amount_cents>=0), currency TEXT NOT NULL DEFAULT 'USD' CHECK(currency='USD'),
  decision TEXT NOT NULL CHECK(decision IN ('approved','rejected')),
  reason TEXT NOT NULL DEFAULT '', reviewed_by TEXT NOT NULL, reviewed_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_receipt_reviews_v3_booking ON booking_receipt_reviews_v3(booking_id);
CREATE TABLE IF NOT EXISTS booking_document_publication_v3 (
  document_id TEXT PRIMARY KEY, booking_id TEXT NOT NULL,
  slots_json TEXT NOT NULL DEFAULT '[]', publication_status TEXT NOT NULL CHECK(publication_status IN ('published','revoked')),
  updated_by TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_document_publication_v3_booking ON booking_document_publication_v3(booking_id);
CREATE TABLE IF NOT EXISTS booking_operations_audit_v3 (
  id TEXT PRIMARY KEY, booking_id TEXT NOT NULL, action TEXT NOT NULL, target_id TEXT NOT NULL,
  actor TEXT NOT NULL, detail_json TEXT NOT NULL DEFAULT '{}', created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_booking_operations_audit_v3_booking ON booking_operations_audit_v3(booking_id,created_at);

-- Booking Experience 3.0 Stage 2A: independent progress for each required document.
CREATE TABLE IF NOT EXISTS booking_document_requirement_state_v3 (
  booking_id TEXT NOT NULL, requirement_key TEXT NOT NULL,
  state TEXT NOT NULL CHECK(state IN ('pending','preparing','needs_correction')),
  updated_by TEXT NOT NULL, updated_at TEXT NOT NULL,
  PRIMARY KEY(booking_id,requirement_key)
);

-- Stage 3: operational records are additive and never delete financial history.
CREATE TABLE IF NOT EXISTS booking_service_operations_v3 (
 booking_id TEXT NOT NULL, service_key TEXT NOT NULL, scope TEXT NOT NULL,
 availability TEXT NOT NULL CHECK(availability IN ('pending','confirmed','unavailable')),
 execution TEXT NOT NULL CHECK(execution IN ('planned','in_progress','completed','delayed','rescheduled')),
 reference TEXT NOT NULL DEFAULT '', note TEXT NOT NULL DEFAULT '', updated_by TEXT NOT NULL, updated_at TEXT NOT NULL,
 PRIMARY KEY(booking_id,service_key)
);
CREATE TABLE IF NOT EXISTS booking_manager_v3 (
 booking_id TEXT PRIMARY KEY, member_id TEXT NOT NULL, updated_by TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS booking_cancellation_v3 (
 booking_id TEXT PRIMARY KEY, reason TEXT NOT NULL, actor TEXT NOT NULL, created_at TEXT NOT NULL,
 paid_cents INTEGER NOT NULL CHECK(paid_cents>=0), historical_unverified INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS booking_refunds_v3 (
 id TEXT PRIMARY KEY, booking_id TEXT NOT NULL, amount_cents INTEGER NOT NULL CHECK(amount_cents>0),
 reference TEXT NOT NULL, actor TEXT NOT NULL, created_at TEXT NOT NULL,
 UNIQUE(booking_id,reference)
);
CREATE TABLE IF NOT EXISTS booking_cancel_request_v3 (
 booking_id TEXT PRIMARY KEY, created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS booking_itinerary_execution_v3 (
 booking_id TEXT NOT NULL, item_id TEXT NOT NULL, state TEXT NOT NULL CHECK(state IN ('planned','in_progress','completed','delayed','rescheduled')),
 updated_by TEXT NOT NULL, updated_at TEXT NOT NULL, PRIMARY KEY(booking_id,item_id)
);
CREATE INDEX IF NOT EXISTS idx_booking_manager_v3_member ON booking_manager_v3(member_id);
CREATE INDEX IF NOT EXISTS idx_booking_refunds_v3_booking ON booking_refunds_v3(booking_id);

-- Serialize competing operations on one booking; no change to existing tables.
CREATE TABLE IF NOT EXISTS booking_mutation_lock_v3 (booking_id TEXT PRIMARY KEY,token TEXT NOT NULL,expires_at INTEGER NOT NULL);

-- Stage 4: private feedback and immutable financial closeout.
CREATE TABLE IF NOT EXISTS booking_travel_feedback_v3 (booking_id TEXT PRIMARY KEY, rating INTEGER NOT NULL CHECK(rating BETWEEN 1 AND 5), comment TEXT NOT NULL, created_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS booking_financial_close_v3 (booking_id TEXT PRIMARY KEY, paid_cents INTEGER NOT NULL, refunded_cents INTEGER NOT NULL, expense_cents INTEGER NOT NULL, retained_cents INTEGER NOT NULL, reason TEXT NOT NULL, actor TEXT NOT NULL, created_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS booking_itinerary_times_v3 (booking_id TEXT NOT NULL, item_id TEXT NOT NULL, time_local TEXT, end_time_local TEXT, PRIMARY KEY(booking_id,item_id));
CREATE TABLE IF NOT EXISTS booking_umrah_certificates_v3 (booking_id TEXT NOT NULL, position INTEGER NOT NULL, id TEXT NOT NULL UNIQUE, name TEXT NOT NULL, issued_at TEXT NOT NULL, actor TEXT NOT NULL, PRIMARY KEY(booking_id,position));

-- Release QA: historical reconciliations are explicit external evidence, not inferred from legacy statuses.
CREATE TABLE IF NOT EXISTS booking_payment_reconciliation_v3 (booking_id TEXT PRIMARY KEY, added_cents INTEGER NOT NULL CHECK(added_cents>=0), reference TEXT NOT NULL, reason TEXT NOT NULL, actor TEXT NOT NULL, created_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS booking_certificate_history_v3 (id TEXT PRIMARY KEY, booking_id TEXT NOT NULL, position INTEGER NOT NULL, name TEXT NOT NULL, issued_at TEXT NOT NULL, original_actor TEXT NOT NULL, reason TEXT NOT NULL, action TEXT NOT NULL, changed_by TEXT NOT NULL, changed_at TEXT NOT NULL, replacement_id TEXT);

-- Release QA: bounded APNs retries, no destructive schema changes.
CREATE TABLE IF NOT EXISTS booking_push_delivery_v3(
 id TEXT PRIMARY KEY,event_id TEXT NOT NULL,booking_id TEXT NOT NULL,event_type TEXT NOT NULL,expected_status TEXT,device_token TEXT NOT NULL,created_at TEXT NOT NULL,next_attempt_at TEXT NOT NULL,state TEXT NOT NULL,attempts INTEGER NOT NULL DEFAULT 0,lease_token TEXT,lease_until TEXT,last_error TEXT
);
CREATE INDEX IF NOT EXISTS booking_push_delivery_v3_due ON booking_push_delivery_v3(state,next_attempt_at);
CREATE INDEX IF NOT EXISTS booking_push_delivery_v3_event ON booking_push_delivery_v3(event_id);

-- Public guide profile extras. Existing employee records and photos are unchanged.
CREATE TABLE IF NOT EXISTS team_guide_details (
 member_id TEXT PRIMARY KEY REFERENCES team_members(id) ON DELETE CASCADE,
 experience_years INTEGER CHECK(experience_years BETWEEN 1 AND 80),
 languages_json TEXT NOT NULL DEFAULT '[]',
 intro_video_url TEXT
);
-- Read-only analyst chat: only superadmin; stored on existing HOTELS_DB.
CREATE TABLE IF NOT EXISTS intelligence_ai_threads (
  id TEXT PRIMARY KEY, title TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS intelligence_ai_messages (
  id TEXT PRIMARY KEY, thread_id TEXT NOT NULL, role TEXT NOT NULL CHECK(role IN ('user','assistant')),
  content TEXT NOT NULL, created_at TEXT NOT NULL,
  FOREIGN KEY(thread_id) REFERENCES intelligence_ai_threads(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_intelligence_ai_messages_thread ON intelligence_ai_messages(thread_id, created_at);

-- Free-tier safety: total chat requests per UTC day (independent of thread).
CREATE TABLE IF NOT EXISTS intelligence_ai_usage (day TEXT PRIMARY KEY, requests INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS intelligence_devices (
 platform TEXT NOT NULL, visitor_id TEXT NOT NULL, internal INTEGER NOT NULL DEFAULT 0 CHECK(internal IN (0,1)),
 model TEXT NOT NULL DEFAULT '', os_version TEXT NOT NULL DEFAULT '', country TEXT NOT NULL DEFAULT '', city TEXT NOT NULL DEFAULT '',
 last_seen TEXT NOT NULL DEFAULT '', PRIMARY KEY(platform, visitor_id)
);
CREATE INDEX IF NOT EXISTS idx_intelligence_events_visitor ON intelligence_events(platform, visitor_id, occurred_at);
CREATE VIEW IF NOT EXISTS intelligence_external_events AS SELECT e.* FROM intelligence_events e
 WHERE NOT EXISTS (SELECT 1 FROM intelligence_devices d WHERE d.platform=e.platform AND d.visitor_id=e.visitor_id AND d.internal=1);
