WITH input AS (SELECT ?4 AS data)
INSERT INTO kb_partner_contract(org,id,partner,number,kind,start_day,end_day,release_days,payment_days,
 tariff_minor,currency,unit,quota,revision,archived,author,created,editor,changed,document)
SELECT a.org,?6,p.id,json_extract(data,'$.number'),json_extract(data,'$.kind'),
 json_extract(data,'$.startDay'),json_extract(data,'$.endDay'),json_extract(data,'$.releaseDays'),
 json_extract(data,'$.paymentDays'),json_extract(data,'$.tariffMinor'),json_extract(data,'$.currency'),
 json_extract(data,'$.unit'),json_extract(data,'$.quota'),1,0,a.uid,unixepoch(),a.uid,unixepoch(),?7
FROM kb_partner_editor a JOIN kb_partner p ON p.org=a.org CROSS JOIN input
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND p.id=?5 AND p.archived=0
 AND p.revision=json_extract(data,'$.partnerRevision') AND json_extract(data,'$.revision')=0
 AND json_extract(data,'$.archived')=0
 AND (SELECT count(*) FROM kb_partner_contract WHERE org=a.org)<1000
ON CONFLICT(org,id) DO NOTHING
RETURNING id,revision
