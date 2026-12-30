-- Commit deletion intent with the same HOTELS_DB transaction as the account.
CREATE TABLE IF NOT EXISTS ios_deleted_chat_objects (
 object_key TEXT PRIMARY KEY NOT NULL, queued_at TEXT NOT NULL
);
