SELECT payload_json,observed_at FROM pilot_flight_observations
WHERE number=?1 AND date_local=?2 AND time_local=?3 AND origin=?4 AND destination=?5
  AND unixepoch(observed_at) BETWEEN unixepoch()-1800 AND unixepoch()
LIMIT 1
