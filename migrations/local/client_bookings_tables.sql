-- Additional BOOKINGS_DB definitions for initializing an empty client environment.
CREATE TABLE IF NOT EXISTS client_package_messages (id INTEGER PRIMARY KEY AUTOINCREMENT,package_id TEXT NOT NULL,revision INTEGER NOT NULL,sender TEXT NOT NULL,body TEXT NOT NULL,created_at TEXT NOT NULL,request_id TEXT NOT NULL,UNIQUE(package_id,sender,request_id));
CREATE TABLE IF NOT EXISTS client_package_room_requests (package_id TEXT NOT NULL,revision INTEGER NOT NULL,adults INTEGER NOT NULL,rooms INTEGER NOT NULL,state TEXT NOT NULL,note TEXT NOT NULL,updated_at TEXT NOT NULL,PRIMARY KEY(package_id,revision));
CREATE TABLE IF NOT EXISTS client_saved_package_versions(package_id TEXT NOT NULL,revision INTEGER NOT NULL,snapshot_json TEXT NOT NULL,report_json TEXT NOT NULL,created_at TEXT NOT NULL,PRIMARY KEY(package_id,revision),FOREIGN KEY(package_id) REFERENCES business_offers(id));
CREATE TABLE IF NOT EXISTS seo_page_registry (
    page_key TEXT PRIMARY KEY, descriptor_json TEXT NOT NULL, updated_at TEXT NOT NULL
  );

-- Pre-create the same checkout replay protection used by Telegram Mini App.
CREATE TABLE IF NOT EXISTS telegram_mini_checkout_attempts (
  request_id TEXT PRIMARY KEY,
  user_id INTEGER NOT NULL,
  fingerprint TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  result_json TEXT
);
