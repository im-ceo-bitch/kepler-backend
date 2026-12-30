 AND EXISTS(SELECT 1 FROM kb_fin_member_access m WHERE m.org=x.org AND m.uid=i.actor
  AND m.role IN ('owner','admin','operator')
  AND coalesce(m.witness,'owner')=coalesce(
    (SELECT witness FROM kb_connect_job WHERE attempt=x.attempt),
    (SELECT witness FROM kb_messenger_job WHERE attempt=x.attempt),
    coalesce(m.witness,'owner')))
