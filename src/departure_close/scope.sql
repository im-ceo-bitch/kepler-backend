-- One event plus the source revisions constitute the command witness. Portal
-- edits bump the reserved sale revision without ticking the cash clock.
SELECT a.org,a.uid,a.role='owner' AS owner,p.id,b.revision AS bookRevision,
 coalesce(s.revision,0) AS revision,coalesce(s.phase,'planned') AS phase,
 coalesce(json_extract(b.payload,'$.mode'),'manual') AS mode,
 EXISTS(SELECT 1 FROM json_each(b.payload,'$.tasks') t WHERE json_extract(t.value,'$.route')='manual')
 AND EXISTS(SELECT 1 FROM json_each(b.payload,'$.tasks') t WHERE json_extract(t.value,'$.route')='iumrah')
 AND NOT EXISTS(SELECT 1 FROM json_each(b.payload,'$.tasks') t
   WHERE coalesce(json_extract(t.value,'$.route'),'') NOT IN ('manual','iumrah')) AS mixedRoutes,
 NOT EXISTS(SELECT 1 FROM json_each(b.payload,'$.tasks') t
   WHERE json_extract(t.value,'$.route') IS NOT 'iumrah') AS managedRoutes,
 coalesce(k.ready,0) AS managedReady,
 NOT EXISTS(SELECT 1 FROM json_each(b.payload,'$.tasks') t
   WHERE json_extract(t.value,'$.status') IS NOT 'done') AS tasksFinished,
 substr(json_extract(p.payload,'$.name'),1,160) AS name,
 CAST((json_extract(p.payload,'$.startDate')+978318000)/86400 AS INTEGER) AS startDay,
 CAST((json_extract(p.payload,'$.endDate')+978318000)/86400 AS INTEGER) AS endDay,
 (unixepoch()+10800)/86400 AS today,
 json_extract(p.payload,'$.archived') IS NOT 0 OR b.plan_revision IS NOT p.revision AS stale,
 length(trim(coalesce(json_extract(p.payload,'$.product.mealPlan'),'')))>0 AS meals,
 length(trim(coalesce(json_extract(p.payload,'$.product.ziyaratPlan'),''))||
   trim(coalesce(json_extract(p.payload,'$.product.additionalZiyaratPlan'),'')))>0 AS ziyarat,
 json_array(a.org,a.uid,a.token,p.id,p.revision,b.revision,s.revision,c.revision,
    f.revision,k.revision,k.ready,(unixepoch()+10800)/86400,(SELECT sum(x.revision) FROM kb_active_sale x
     WHERE x.org=a.org AND x.group_id=p.id AND x.state='reserved')) AS witness
FROM kb_departure_actor a JOIN kb_planning p ON p.org=a.org AND p.id=?4 AND p.kind='departure'
LEFT JOIN kb_departure_ops b ON b.org=p.org AND b.departure=p.id
LEFT JOIN kb_departure_stage s ON s.org=p.org AND s.departure=p.id
LEFT JOIN (SELECT * FROM kb_fulfillment_gate WHERE org=?3 AND departure=?4) k
 ON k.org=p.org AND k.departure=p.id AND json_extract(b.payload,'$.mode')='iumrah'
LEFT JOIN kb_fin_clock f ON f.org=p.org
LEFT JOIN kb_journey_clock c ON c.org=p.org AND c.departure=p.id
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.manager=1
