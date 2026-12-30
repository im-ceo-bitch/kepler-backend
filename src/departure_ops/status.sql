-- Only modify the requested status, never the assignee, amounts or scope.
WITH target AS (
  SELECT a.uid,task.key AS idx
  FROM kb_departure_actor a JOIN kb_departure_ops b ON b.org=a.org AND b.departure=?4
  JOIN kb_planning p ON p.org=b.org AND p.id=b.departure AND p.kind='departure'
  JOIN json_each(b.payload,'$.tasks') task
  JOIN kb_departure_member m ON m.org=b.org AND m.uid=json_extract(task.value,'$.assigneeID')
    AND m.token=json_extract(task.value,'$.memberToken')
  WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.token=?9
    AND p.revision=b.plan_revision AND json_extract(p.payload,'$.archived')=0
    AND json_extract(task.value,'$.id')=?7 AND (a.manager=1 OR a.uid=m.uid)
)
UPDATE kb_departure_ops SET payload=json_set(payload,'$.tasks['||target.idx||'].status',?8),
 editor=target.uid,changed=unixepoch(),revision=revision+1
FROM target
WHERE org=?3 AND departure=?4 AND revision=CAST(?5 AS INTEGER) AND plan_revision=CAST(?6 AS INTEGER)
RETURNING revision
