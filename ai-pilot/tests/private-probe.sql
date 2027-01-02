CREATE TABLE IF NOT EXISTS ai_pilot_qa(
  id INTEGER PRIMARY KEY CHECK(id=1),
  state TEXT NOT NULL, step TEXT, checks TEXT, finished INTEGER
);
INSERT OR IGNORE INTO ai_pilot_qa(id,state) VALUES(1,'ready');
