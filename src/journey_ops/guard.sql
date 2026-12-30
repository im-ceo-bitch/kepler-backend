WHERE token=?6 AND revision=CAST(?7 AS INTEGER)
), mine AS (
 SELECT json_extract(j.value,'$.groupID') AS group_id
 FROM a JOIN kb_departure_ops b ON b.org=a.org AND b.departure=a.departure,json_each(b.payload,'$.tasks') j
 WHERE a.mode='guide' AND json_extract(j.value,'$.component')='guide'
 AND json_extract(j.value,'$.assigneeID')=a.uid AND json_extract(j.value,'$.memberToken')=a.token
)
