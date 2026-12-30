-- HOTELS_DB. Start taking new status events only after this migration.
CREATE TABLE IF NOT EXISTS ios_delivery_events (
 event_id TEXT PRIMARY KEY NOT NULL, handled_at TEXT NOT NULL);
INSERT OR IGNORE INTO ios_delivery_events(event_id, handled_at)
 VALUES ('_started', strftime('%Y-%m-%dT%H:%M:%fZ','now'));
CREATE TABLE IF NOT EXISTS ios_delivery_test_limits (
 installation_id TEXT PRIMARY KEY NOT NULL, next_at TEXT NOT NULL);

-- A submitted receipt is the durable source of work. Keep delivery state per
-- Business installation so one failed device never causes a second fan-out.
CREATE TABLE IF NOT EXISTS ios_receipt_staff_delivery (
 receipt_id TEXT NOT NULL REFERENCES booking_payment_receipts(id) ON DELETE CASCADE,
 device_token TEXT NOT NULL REFERENCES business_push_devices(device_token) ON DELETE CASCADE,
 state TEXT NOT NULL DEFAULT 'pending' CHECK(state IN ('pending','sent','failed')),
 attempts INTEGER NOT NULL DEFAULT 0,
 due_at TEXT NOT NULL,
 lease_token TEXT,
 last_error TEXT,
 updated_at TEXT NOT NULL,
 PRIMARY KEY(receipt_id,device_token)
);
