-- BOOKINGS_DB only. Apply after baseline/BOOKINGS_DB.sql on a fresh staging copy.
-- No secrets, test data, destructive DDL or upserts into customer records.
CREATE TABLE IF NOT EXISTS booking_telegram_links (token_hash TEXT PRIMARY KEY, booking_id TEXT NOT NULL REFERENCES bookings(id) ON DELETE CASCADE, created_at TEXT NOT NULL, expires_at TEXT NOT NULL, used_at TEXT, claim_id TEXT);
CREATE TABLE IF NOT EXISTS telegram_mini_pending(token_hash TEXT PRIMARY KEY, booking_id TEXT NOT NULL, ciphertext TEXT NOT NULL, iv TEXT NOT NULL, language TEXT NOT NULL, expires_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS telegram_mini_credentials(booking_id TEXT PRIMARY KEY, telegram_user_id INTEGER NOT NULL, chat_id INTEGER NOT NULL, booking_token_ciphertext TEXT NOT NULL, booking_token_iv TEXT NOT NULL, language TEXT NOT NULL, last_status TEXT, last_payment_status TEXT, last_confirmation_number TEXT, notifications_enabled INTEGER NOT NULL DEFAULT 1, updated_at TEXT NOT NULL);
CREATE VIEW IF NOT EXISTS telegram_mini_active AS SELECT c.* FROM telegram_mini_credentials c JOIN booking_telegram_subscriptions s ON s.booking_id=c.booking_id AND s.telegram_id=CAST(c.telegram_user_id AS TEXT) AND s.disabled_at IS NULL JOIN bookings b ON b.id=c.booking_id;
CREATE TABLE IF NOT EXISTS telegram_care_messages(id INTEGER PRIMARY KEY AUTOINCREMENT,user_id TEXT NOT NULL,role TEXT NOT NULL,body TEXT NOT NULL,external_id TEXT NOT NULL,created_at TEXT NOT NULL,delivery TEXT NOT NULL DEFAULT 'sent',UNIQUE(user_id,external_id));
CREATE TABLE IF NOT EXISTS telegram_care_threads(user_id TEXT PRIMARY KEY, display_name TEXT NOT NULL, locale TEXT NOT NULL, mode TEXT NOT NULL DEFAULT 'auto', topic TEXT NOT NULL DEFAULT '', updated_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS telegram_mini_preferences(telegram_user_id INTEGER PRIMARY KEY, language TEXT NOT NULL DEFAULT 'ru', pinned_message_id INTEGER, updated_at TEXT NOT NULL);

CREATE INDEX IF NOT EXISTS idx_mini_lookup ON telegram_mini_credentials(telegram_user_id,updated_at);
CREATE INDEX IF NOT EXISTS idx_mini_pending_booking ON telegram_mini_pending(booking_id);
CREATE INDEX IF NOT EXISTS idx_mini_pending_expiry ON telegram_mini_pending(expires_at);
CREATE INDEX IF NOT EXISTS idx_care_recent_by_user ON telegram_care_messages(user_id,role,created_at);
