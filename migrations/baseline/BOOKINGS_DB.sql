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
CREATE TABLE IF NOT EXISTS booking_events (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          booking_id TEXT NOT NULL,
          status TEXT NOT NULL,
          actor_type TEXT NOT NULL,
          actor_id TEXT NOT NULL,
          note TEXT NOT NULL DEFAULT '',
          created_at TEXT NOT NULL,
          FOREIGN KEY (booking_id) REFERENCES bookings(id) ON DELETE CASCADE
        );
CREATE TABLE IF NOT EXISTS booking_documents (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          booking_id TEXT NOT NULL,
          traveler_index INTEGER NOT NULL,
          kind TEXT NOT NULL,
          r2_key TEXT NOT NULL,
          file_name TEXT NOT NULL,
          content_type TEXT NOT NULL,
          size_bytes INTEGER NOT NULL,
          created_at TEXT NOT NULL,
          FOREIGN KEY (booking_id) REFERENCES bookings(id) ON DELETE CASCADE
        );
CREATE TABLE IF NOT EXISTS chat_threads (
        booking_id TEXT PRIMARY KEY,
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL,
        last_message_at TEXT NOT NULL DEFAULT '',
        last_message_preview TEXT NOT NULL DEFAULT '',
        last_sender_type TEXT,
        pilgrim_last_read_at TEXT,
        staff_last_read_at TEXT,
        FOREIGN KEY (booking_id) REFERENCES bookings(id) ON DELETE CASCADE
      );
CREATE TABLE IF NOT EXISTS chat_messages (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        booking_id TEXT NOT NULL,
        sender_type TEXT NOT NULL,
        sender_id TEXT NOT NULL,
        body TEXT NOT NULL,
        created_at TEXT NOT NULL,
        FOREIGN KEY (booking_id) REFERENCES bookings(id) ON DELETE CASCADE
      );
CREATE TABLE IF NOT EXISTS storefront_package_cache (
        cache_key TEXT PRIMARY KEY,
        payload_json TEXT NOT NULL,
        generated_at TEXT NOT NULL,
        expires_at TEXT NOT NULL,
        item_count INTEGER NOT NULL DEFAULT 0,
        is_complete INTEGER NOT NULL DEFAULT 0
      );
CREATE TABLE IF NOT EXISTS storefront_package_snapshots (
        package_id TEXT PRIMARY KEY,
        entry_mode TEXT NOT NULL,
        payload_json TEXT NOT NULL,
        generated_at TEXT NOT NULL,
        expires_at TEXT NOT NULL,
        parent_package_id TEXT
      );
CREATE TABLE IF NOT EXISTS storefront_flight_refresh_progress (
        cache_key TEXT PRIMARY KEY,
        next_offset INTEGER NOT NULL DEFAULT 0,
        candidate_count INTEGER NOT NULL DEFAULT 0,
        engine_version INTEGER NOT NULL,
        expires_at TEXT NOT NULL
      );
CREATE TABLE IF NOT EXISTS telegram_booking_consents (
      ticket_hash TEXT PRIMARY KEY, telegram_id TEXT NOT NULL, telegram_name TEXT NOT NULL DEFAULT '',
      created_at TEXT NOT NULL, expires_at TEXT NOT NULL, used_at TEXT
    );
CREATE TABLE IF NOT EXISTS booking_telegram_subscriptions (
      booking_id TEXT PRIMARY KEY, telegram_id TEXT NOT NULL, telegram_name TEXT NOT NULL DEFAULT '',
      connected_at TEXT NOT NULL, disabled_at TEXT,
      FOREIGN KEY (booking_id) REFERENCES bookings(id) ON DELETE CASCADE
    );
CREATE TABLE IF NOT EXISTS booking_telegram_outbox (
      booking_id TEXT NOT NULL, status TEXT NOT NULL, created_at TEXT NOT NULL,
      delivered_at TEXT, attempts INTEGER NOT NULL DEFAULT 0, last_error TEXT NOT NULL DEFAULT '',
      PRIMARY KEY (booking_id, status),
      FOREIGN KEY (booking_id) REFERENCES bookings(id) ON DELETE CASCADE
    );
CREATE TABLE IF NOT EXISTS booking_telegram_links (token_hash TEXT PRIMARY KEY, booking_id TEXT NOT NULL REFERENCES bookings(id) ON DELETE CASCADE, created_at TEXT NOT NULL, expires_at TEXT NOT NULL, used_at TEXT, claim_id TEXT);
CREATE TABLE IF NOT EXISTS staff_recovery_state (
 id INTEGER PRIMARY KEY CHECK(id=1), credential_version INTEGER NOT NULL DEFAULT 0,
 password_salt TEXT, password_hash TEXT, challenge_id TEXT, code_hash TEXT,
 expires_at INTEGER NOT NULL DEFAULT 0, attempts INTEGER NOT NULL DEFAULT 0,
 sent_at INTEGER NOT NULL DEFAULT 0, window_start INTEGER NOT NULL DEFAULT 0,
 window_count INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS booking_creation_delivery_v1 (
 booking_id TEXT PRIMARY KEY, request_hash TEXT NOT NULL UNIQUE, channel TEXT NOT NULL,
 locale TEXT NOT NULL, device_token TEXT, environment TEXT NOT NULL,
 contact_done INTEGER NOT NULL DEFAULT 0, push_done INTEGER NOT NULL DEFAULT 0,
 attempts INTEGER NOT NULL DEFAULT 0, next_attempt_at TEXT NOT NULL, lease_token TEXT,
 lease_until TEXT, created_at TEXT NOT NULL, last_error TEXT);
CREATE INDEX IF NOT EXISTS idx_bookings_status_created ON bookings(status, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_bookings_created ON bookings(created_at DESC);
CREATE INDEX IF NOT EXISTS idx_booking_events_booking ON booking_events(booking_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_booking_documents_booking ON booking_documents(booking_id, traveler_index, id);
CREATE INDEX IF NOT EXISTS idx_chat_messages_booking_id ON chat_messages(booking_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_chat_threads_updated ON chat_threads(updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_storefront_package_cache_expiry ON storefront_package_cache(expires_at);
CREATE INDEX IF NOT EXISTS idx_storefront_package_snapshots_expiry ON storefront_package_snapshots(expires_at);
CREATE INDEX IF NOT EXISTS idx_storefront_package_snapshots_mode ON storefront_package_snapshots(entry_mode, generated_at);
CREATE INDEX IF NOT EXISTS idx_booking_tg_outbox_due ON booking_telegram_outbox(delivered_at, attempts, created_at);
CREATE INDEX IF NOT EXISTS idx_booking_telegram_links_booking ON booking_telegram_links(booking_id, expires_at);
CREATE INDEX IF NOT EXISTS idx_creation_delivery_due ON booking_creation_delivery_v1(next_attempt_at,lease_until);
CREATE TABLE IF NOT EXISTS business_offers (id TEXT PRIMARY KEY, request_hash TEXT NOT NULL UNIQUE, token TEXT NOT NULL UNIQUE, token_hash TEXT NOT NULL UNIQUE, staff_login TEXT NOT NULL, source TEXT NOT NULL DEFAULT 'offer', last_edit_hash TEXT, state TEXT NOT NULL DEFAULT 'active', revision INTEGER NOT NULL DEFAULT 1, snapshot_json TEXT NOT NULL, cost_json TEXT NOT NULL, draft_json TEXT NOT NULL, lang TEXT NOT NULL, total_cents INTEGER NOT NULL, travelers INTEGER NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, expires_at TEXT NOT NULL, sent_at TEXT, first_viewed_at TEXT, views INTEGER NOT NULL DEFAULT 0, booking_id TEXT UNIQUE, converted_at TEXT, email_status TEXT NOT NULL DEFAULT 'not_requested');
CREATE TABLE IF NOT EXISTS business_offer_native_acceptances (offer_id TEXT PRIMARY KEY, request_hash TEXT NOT NULL, proof_hash TEXT NOT NULL UNIQUE, FOREIGN KEY(offer_id) REFERENCES business_offers(id));
CREATE INDEX IF NOT EXISTS idx_business_offers_created ON business_offers(created_at DESC);
CREATE TABLE IF NOT EXISTS business_offer_events (id INTEGER PRIMARY KEY AUTOINCREMENT, offer_id TEXT NOT NULL, kind TEXT NOT NULL, created_at TEXT NOT NULL, FOREIGN KEY(offer_id) REFERENCES business_offers(id) ON DELETE CASCADE);-- IUMRAH · Public viewing links — additive, no private data or raw token stored.
-- Applied by scripts/apply-package-schema.mjs before publishing the one Worker.
CREATE TABLE IF NOT EXISTS booking_public_shares (
  token_hash TEXT PRIMARY KEY NOT NULL,
  booking_id TEXT NOT NULL REFERENCES bookings(id) ON DELETE CASCADE,
  created_at TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  revoked_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_booking_public_shares_booking_id
  ON booking_public_shares (booking_id);
CREATE INDEX IF NOT EXISTS idx_booking_public_shares_expiry
  ON booking_public_shares (expires_at);
