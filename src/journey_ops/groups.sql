SELECT g.* FROM a JOIN kb_journey_schedule g ON g.org=a.org AND g.departure=a.departure
 WHERE a.mode<>'guide' OR g.group_id IN (SELECT group_id FROM mine) ORDER BY g.position
