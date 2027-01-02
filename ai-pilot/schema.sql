-- Separate pilot database. Only hashed grants and bounded technical traces.
CREATE TABLE IF NOT EXISTS ai_devices (
  id TEXT PRIMARY KEY,
  code_hash TEXT UNIQUE,
  token_hash TEXT UNIQUE,
  expires INTEGER NOT NULL,
  CHECK ((code_hash IS NULL) <> (token_hash IS NULL))
);
CREATE TABLE IF NOT EXISTS ai_runs (
  id TEXT PRIMARY KEY,
  device TEXT NOT NULL REFERENCES ai_devices(id) ON DELETE CASCADE,
  started INTEGER NOT NULL,
  mode TEXT NOT NULL CHECK(mode IN ('hotels','chat')),
  revision INTEGER,
  state TEXT NOT NULL,
  elapsed_ms INTEGER
);
CREATE INDEX IF NOT EXISTS ai_runs_scope ON ai_runs(device,started);
-- Optional owner diagnostic for a completed chat that returned hotel cards.
-- No response content, catalogue rows, prompts, identities or credentials.
CREATE TABLE IF NOT EXISTS ai_receipts (
  run TEXT PRIMARY KEY REFERENCES ai_runs(id) ON DELETE CASCADE,
  model TEXT NOT NULL CHECK (length(model) BETWEEN 1 AND 128),
  cards INTEGER NOT NULL CHECK (cards BETWEEN 1 AND 3),
  first_text_ms INTEGER NOT NULL CHECK (first_text_ms >= 0),
  completed_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS ai_receipts_latest ON ai_receipts(model,completed_at DESC);

-- Optional 04 migration on the private pilot D1. One publication per search.
-- Visibility is gated by ai_runs.state='complete'. Device revocation cascades.
-- No free text, passenger identities, travel dates or private quotes.
CREATE TABLE IF NOT EXISTS ai_travel_drafts (
  run TEXT PRIMARY KEY REFERENCES ai_runs(id) ON DELETE CASCADE,
  device TEXT NOT NULL REFERENCES ai_devices(id) ON DELETE CASCADE,
  draft_id TEXT NOT NULL,
  revision INTEGER NOT NULL CHECK (revision BETWEEN 1 AND 1000000),
  context_hash TEXT NOT NULL CHECK (length(context_hash)=43),
  options TEXT NOT NULL CHECK (length(options)<=4096),
  expires INTEGER NOT NULL,
  request_id TEXT,
  receipt_id TEXT UNIQUE,
  selected_offer TEXT,
  selected_at INTEGER,
  UNIQUE(device,request_id),
  CHECK ((request_id IS NULL AND receipt_id IS NULL AND selected_offer IS NULL AND selected_at IS NULL)
      OR (request_id IS NOT NULL AND receipt_id IS NOT NULL AND selected_offer IS NOT NULL AND selected_at IS NOT NULL))
);
CREATE INDEX IF NOT EXISTS ai_travel_scope ON ai_travel_drafts(device,draft_id,revision DESC);

-- Test checkout only. No contact, guest token, quote proof or transcript.
CREATE TABLE IF NOT EXISTS ai_booking_operations (
  device TEXT NOT NULL REFERENCES ai_devices(id) ON DELETE CASCADE,
  request_id TEXT NOT NULL,
  private_id TEXT NOT NULL UNIQUE,
  run TEXT NOT NULL UNIQUE REFERENCES ai_travel_drafts(run) ON DELETE CASCADE,
  draft_id TEXT NOT NULL, revision INTEGER NOT NULL,
  receipt_id TEXT NOT NULL UNIQUE, offer_id TEXT NOT NULL,
  locale TEXT NOT NULL,
  quote_id TEXT UNIQUE, booking_id TEXT UNIQUE,
  party_cents INTEGER NOT NULL CHECK (party_cents>0),
  unit_cents INTEGER NOT NULL CHECK (unit_cents>0),
  state TEXT NOT NULL CHECK (state IN ('preparing','ready','committing','booked','cancelled','invalid')),
  created INTEGER NOT NULL, expires INTEGER NOT NULL, confirmed INTEGER, finished INTEGER,
  PRIMARY KEY(device,request_id),
  CHECK (state!='booked' OR (booking_id IS NOT NULL AND quote_id IS NOT NULL AND confirmed IS NOT NULL))
);
CREATE UNIQUE INDEX IF NOT EXISTS ai_one_booking_per_draft ON ai_booking_operations(device,draft_id)
  WHERE state IN ('committing','booked');
CREATE INDEX IF NOT EXISTS ai_booking_last ON ai_booking_operations(device,confirmed DESC);
CREATE TABLE IF NOT EXISTS ai_booking_audit (
  device TEXT NOT NULL, request_id TEXT NOT NULL, stage TEXT NOT NULL, at INTEGER NOT NULL,
  PRIMARY KEY(device,request_id,stage),
  FOREIGN KEY(device,request_id) REFERENCES ai_booking_operations(device,request_id) ON DELETE CASCADE
);

-- Block 08. One UTC-day counter, independent of all grants and device IDs.
-- Keep on leave, unpair and credential rotation. Reapplying preserves usage.
CREATE TABLE IF NOT EXISTS ai_generation_budget (
  id INTEGER PRIMARY KEY CHECK (id=1),
  day_utc INTEGER NOT NULL CHECK (day_utc>=0),
  used INTEGER NOT NULL CHECK (used BETWEEN 1 AND 160),
  blocked_until INTEGER NOT NULL CHECK (blocked_until>=0)
);
