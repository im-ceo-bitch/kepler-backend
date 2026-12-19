-- FLIGHTS_DB only. Observation is not ticketing.
CREATE TABLE IF NOT EXISTS kb_monitor(
 source TEXT NOT NULL,flight TEXT NOT NULL,origin TEXT NOT NULL,destination TEXT NOT NULL,
 departure TEXT NOT NULL,amount INTEGER NOT NULL CHECK(amount>0),currency TEXT NOT NULL,
 observed INTEGER NOT NULL,expires INTEGER NOT NULL,PRIMARY KEY(source,flight,origin,destination,departure)
);
CREATE INDEX IF NOT EXISTS kb_monitor_expiry ON kb_monitor(expires);
CREATE TABLE IF NOT EXISTS kb_tick(slot INTEGER PRIMARY KEY, started INTEGER NOT NULL);
