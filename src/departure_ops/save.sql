-- All writes are authorized at commit time. The only prior rates that can
-- survive a change in the directory are immutable snapshots for that very
-- task, date, service and contract. A task on another departure cannot match.
INSERT INTO kb_departure_ops(org,departure,revision,plan_revision,payload,editor,changed)
SELECT a.org,p.id,CAST(?5 AS INTEGER)+1,p.revision,?7,a.uid,unixepoch()
FROM kb_staff_departure a JOIN kb_planning p ON p.org=a.org AND p.kind='departure' AND p.id=?4
LEFT JOIN kb_departure_ops b ON b.org=p.org AND b.departure=p.id
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.manager=1 AND a.token=?8
  AND (a.role='owner' OR (
    (coalesce(b.payload->>'mode','manual')<>'iumrah' AND ?7->>'mode'<>'iumrah') OR
    (b.payload->>'mode'=?7->>'mode' AND b.payload->>'budgetMinor'=?7->>'budgetMinor'
     AND b.payload->>'currency'=?7->>'currency')))
  AND p.revision=CAST(?6 AS INTEGER) AND json_extract(p.payload,'$.archived')=0
  AND coalesce(b.revision,0)=CAST(?5 AS INTEGER)
  AND json_extract(p.payload,'$.maximum')=(SELECT sum(json_extract(g.value,'$.seats')) FROM json_each(?7,'$.groups') g)
  AND NOT EXISTS (
    SELECT 1 FROM json_each(?7,'$.tasks') t
    WHERE NOT EXISTS (
      SELECT 1 FROM kb_staff_member m WHERE m.org=p.org AND m.uid=json_extract(t.value,'$.assigneeID')
        AND m.token=json_extract(t.value,'$.memberToken') AND
          (CASE WHEN m.explicit_duties=0 AND m.role IN ('owner','admin','operator') THEN 1
                WHEN json_extract(t.value,'$.component')='cash' THEN m.cashier
                WHEN json_extract(t.value,'$.component')='guide' THEN m.guide
                ELSE m.sales OR m.booking END))
    OR (json_extract(t.value,'$.contractID') IS NOT NULL
       AND NOT EXISTS (
         SELECT 1 FROM kb_departure_rate c
         -- Bind the tenant directly so SQLite can push it into both arms
         -- of the rate view before joining this task's JSON fields.
         WHERE c.org=?3 AND c.id=json_extract(t.value,'$.contractID')
           AND c.revision=json_extract(t.value,'$.contractRevision')
           AND c.partnerID=json_extract(t.value,'$.tariff.partnerID')
           AND c.partnerRevision=json_extract(t.value,'$.partnerRevision')
           AND c.editionDigest IS json_extract(t.value,'$.editionDigest')
           AND c.editionDigest IS json_extract(t.value,'$.tariff.editionDigest')
           AND c.supplierOrg IS json_extract(t.value,'$.tariff.supplierOrg')
           AND c.tariffMinor=json_extract(t.value,'$.tariff.tariffMinor')
           AND c.currency=json_extract(t.value,'$.tariff.currency')
           AND (c.component='other' OR c.component=json_extract(t.value,'$.component'))
           AND json_extract(t.value,'$.serviceDay') BETWEEN c.startDay AND c.endDay)
       AND NOT EXISTS (
         SELECT 1 FROM json_each(b.payload,'$.tasks') old
         WHERE json_extract(old.value,'$.id')=json_extract(t.value,'$.id')
           AND json_extract(old.value,'$.component')=json_extract(t.value,'$.component')
           AND json_extract(old.value,'$.groupID') IS json_extract(t.value,'$.groupID')
           AND json_extract(old.value,'$.editionDigest') IS json_extract(t.value,'$.editionDigest')
           AND json_extract(old.value,'$.contractID')=json_extract(t.value,'$.contractID')
           AND json_extract(old.value,'$.contractRevision')=json_extract(t.value,'$.contractRevision')
           AND json_extract(old.value,'$.partnerRevision')=json_extract(t.value,'$.partnerRevision')
           AND json_extract(old.value,'$.serviceDay')=json_extract(t.value,'$.serviceDay')
           AND json_extract(old.value,'$.tariff')=json_extract(t.value,'$.tariff'))))
ON CONFLICT(org,departure) DO UPDATE SET revision=excluded.revision,plan_revision=excluded.plan_revision,
    payload=excluded.payload,editor=excluded.editor,changed=excluded.changed
WHERE kb_departure_ops.revision=excluded.revision-1 RETURNING revision
