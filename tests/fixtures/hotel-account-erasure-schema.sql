-- Source DDL, local synthetic fixture only.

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
  client_message_id TEXT,
  FOREIGN KEY (booking_id) REFERENCES business_chat_threads(booking_id) ON DELETE CASCADE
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
