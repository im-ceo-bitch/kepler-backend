WITH input AS (SELECT ?4 AS data)
UPDATE kb_partner_contract AS c SET
 number=json_extract(data,'$.number'),kind=json_extract(data,'$.kind'),
 start_day=json_extract(data,'$.startDay'),end_day=json_extract(data,'$.endDay'),
 release_days=json_extract(data,'$.releaseDays'),payment_days=json_extract(data,'$.paymentDays'),
 tariff_minor=json_extract(data,'$.tariffMinor'),currency=json_extract(data,'$.currency'),
 unit=json_extract(data,'$.unit'),quota=json_extract(data,'$.quota'),
 revision=c.revision+1,archived=json_extract(data,'$.archived'),editor=a.uid,changed=unixepoch()
FROM kb_partner_editor a JOIN kb_partner p ON p.org=a.org CROSS JOIN input
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND p.id=?5 AND p.archived=0
 AND p.revision=json_extract(data,'$.partnerRevision') AND c.org=a.org AND c.id=?6
 AND c.partner=p.id AND c.revision=json_extract(data,'$.revision')
RETURNING id,revision
