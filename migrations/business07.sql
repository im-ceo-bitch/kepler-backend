CREATE TABLE IF NOT EXISTS notification_sound_preferences_v1 (
 device_token TEXT NOT NULL, app_bundle_id TEXT NOT NULL, environment TEXT NOT NULL,
 sound_mode TEXT NOT NULL CHECK(sound_mode IN ('iumrah','system')), updated_at TEXT NOT NULL,
 PRIMARY KEY(device_token,app_bundle_id,environment)
);
CREATE TABLE IF NOT EXISTS kb_chat_outbox (
 message_id TEXT PRIMARY KEY REFERENCES business_chat_messages(id) ON DELETE CASCADE,
 created_at INTEGER NOT NULL, state TEXT NOT NULL CHECK(state IN ('held','delivered','cancelled')) DEFAULT 'held'
);
CREATE INDEX IF NOT EXISTS kb_chat_outbox_pending ON kb_chat_outbox(state,created_at);
