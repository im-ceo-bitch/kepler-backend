SELECT a.uid AS actor,a.manager,a.token,p.id,p.revision AS planRevision,
       substr(json_extract(p.payload,'$.name'),1,160) AS name,
       substr(json_extract(p.payload,'$.product.name'),1,160) AS productName,
       CAST((json_extract(p.payload,'$.startDate')+978318000)/86400 AS INTEGER) AS startDay,
       CAST((json_extract(p.payload,'$.endDate')+978318000)/86400 AS INTEGER) AS endDay,
       json_extract(p.payload,'$.maximum') AS capacity,json_extract(p.payload,'$.archived') AS archived,
       json_extract(p.payload,'$.product.makkahNights') AS makkahNights,
       json_extract(p.payload,'$.product.madinahNights') AS madinahNights,
       length(trim(coalesce(json_extract(p.payload,'$.product.mealPlan'),'')))>0 AS hasMeals,
       length(trim(coalesce(json_extract(p.payload,'$.product.ziyaratPlan'),''))||
              trim(coalesce(json_extract(p.payload,'$.product.additionalZiyaratPlan'),'')))>0 AS hasZiyarat,
       coalesce(stage.phase,'planned') AS phase,
       (coalesce(stage.phase,'planned')<>'planned' OR EXISTS(
          SELECT 1 FROM kb_close_issue x WHERE x.org=p.org AND x.departure=p.id AND a.manager=1)) AS modeLocked,
       coalesce(b.revision,0) AS revision,
       coalesce(b.plan_revision<>p.revision,0) AS stale,
       coalesce(json_extract(b.payload,'$.mode'),'manual') AS mode,
       coalesce(CASE WHEN a.manager=1 THEN (SELECT sum(total) FROM kb_departure_index x
          WHERE x.org=p.org AND x.departure=p.id) ELSE i.total END,0) AS totalTasks,
       coalesce(CASE WHEN a.manager=1 THEN (SELECT sum(done) FROM kb_departure_index x
          WHERE x.org=p.org AND x.departure=p.id) ELSE i.done END,0) AS doneTasks,
       CASE WHEN ?4<>'' THEN b.payload END AS book
FROM kb_staff_departure a JOIN kb_planning p ON p.org=a.org AND p.kind='departure'
LEFT JOIN kb_departure_ops b ON b.org=p.org AND b.departure=p.id
LEFT JOIN kb_departure_stage stage ON stage.org=p.org AND stage.departure=p.id
LEFT JOIN kb_departure_index i ON i.org=p.org AND i.departure=p.id AND i.uid=a.uid AND i.token=a.token
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND (?4='' OR p.id=?4)
  AND (a.manager=1 OR (i.total>0 AND b.plan_revision=p.revision AND json_extract(p.payload,'$.archived')=0))
ORDER BY startDay,p.id LIMIT 501
