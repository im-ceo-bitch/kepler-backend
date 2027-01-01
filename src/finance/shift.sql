-- Event sequence is authoritative, including multiple counts in the same second.
WITH actor AS MATERIALIZED (SELECT uid FROM kb_fin_permitted WHERE hash=?1 AND device=?2 AND org=?3),
 boundary AS (
  SELECT seq,created,expected FROM kb_fin_event
  WHERE org=?3 AND actor=(SELECT uid FROM actor) AND kind='count'
  ORDER BY seq DESC LIMIT 1
 ), flow AS (
  SELECT coalesce(sum(CASE WHEN delta>0 THEN delta END),0) incomingMinor,
         coalesce(sum(CASE WHEN delta<0 THEN -delta END),0) outgoingMinor,
         coalesce((SELECT expected FROM boundary),0) openingMinor
  FROM kb_fin_movement WHERE org=?3 AND account=(SELECT uid FROM actor)
   AND seq>coalesce((SELECT seq FROM boundary),0)
 )
SELECT (SELECT created FROM boundary) since, openingMinor,incomingMinor,outgoingMinor,
 openingMinor+incomingMinor-outgoingMinor expectedMinor FROM flow WHERE EXISTS(SELECT 1 FROM actor)
