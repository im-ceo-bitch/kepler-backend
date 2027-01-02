CREATE TABLE pilot_flight_observations (
  number TEXT NOT NULL, date_local TEXT NOT NULL, time_local TEXT NOT NULL,
  origin TEXT NOT NULL, destination TEXT NOT NULL,
  observed_at TEXT NOT NULL,
  payload_json TEXT NOT NULL CHECK(length(payload_json)<=262144 AND json_valid(payload_json)),
  PRIMARY KEY (number, date_local, time_local, origin, destination)
);
