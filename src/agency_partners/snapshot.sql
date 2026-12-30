-- A single statement captures both lists under the same authority and version.
-- No keys, ciphertext, profile details or partner data from other organizations.
SELECT
 (SELECT json_group_array(json_object(
  'id',p.id,'name',p.name,'kind',p.kind,'contact',p.contact,'revision',p.revision,
  'archived',p.archived,'author',p.author,'created',p.created,'editor',p.editor,'changed',p.changed
 )) FROM kb_partner p WHERE p.org=a.org) AS partners,
 (SELECT json_group_array(json_object(
  'id',c.id,'partner',c.partner,'number',c.number,'kind',c.kind,
  'startDay',c.start_day,'endDay',c.end_day,'paymentDays',c.payment_days,'releaseDays',c.release_days,
  'tariffMinor',c.tariff_minor,'currency',c.currency,'unit',c.unit,'quota',c.quota,'revision',c.revision,
  'archived',c.archived,'author',c.author,'created',c.created,'editor',c.editor,'changed',c.changed
 )) FROM kb_partner_contract c WHERE c.org=a.org) AS contracts
FROM kb_partner_editor a WHERE a.hash=?1 AND a.device=?2 AND a.org=?3
