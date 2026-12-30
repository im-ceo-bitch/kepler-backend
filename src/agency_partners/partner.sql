-- ?4 is a validated, canonical JSON command. Version zero is create only.
WITH input AS (SELECT ?4 AS data)
INSERT INTO kb_partner(org,id,name,kind,contact,revision,archived,author,created,editor,changed)
SELECT a.org,?5,json_extract(data,'$.name'),json_extract(data,'$.kind'),json_extract(data,'$.contact'),
 json_extract(data,'$.revision')+1,json_extract(data,'$.archived'),a.uid,unixepoch(),a.uid,unixepoch()
FROM kb_partner_editor a CROSS JOIN input
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3
AND ((json_extract(data,'$.revision')=0 AND json_extract(data,'$.archived')=0
      AND (SELECT count(*) FROM kb_partner WHERE org=a.org)<300)
 OR EXISTS(SELECT 1 FROM kb_partner p WHERE p.org=a.org AND p.id=?5
     AND p.revision=json_extract(data,'$.revision')))
ON CONFLICT(org,id) DO UPDATE SET
 name=excluded.name,kind=excluded.kind,contact=excluded.contact,revision=excluded.revision,
 archived=excluded.archived,editor=excluded.editor,changed=excluded.changed
WHERE kb_partner.revision=excluded.revision-1
RETURNING id,revision
