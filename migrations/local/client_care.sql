-- HOTELS_DB, local preview only. Keep client receipts separate from staff unread state.
CREATE TABLE IF NOT EXISTS kepler_client_chat_reads (
    scope_key TEXT PRIMARY KEY,
    message_cursor INTEGER NOT NULL CHECK (message_cursor >= 0),
    opened_at TEXT NOT NULL
);
