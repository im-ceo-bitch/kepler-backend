-- Only the Worker constructs payload/state, after validating the requested transition.
-- Repeat all mutable authorization, identity, import and version checks at commit.
WITH c AS (SELECT json_extract(?5,'$.action') op,json_extract(?5,'$.id') cid,
 json_extract(?5,'$.revision') rev,json_extract(?5,'$.version') v,json_extract(?5,'$.active') av,
 json_extract(?5,'$.state') next,json_extract(?5,'$.payload') data)
INSERT INTO kb_supplier_log(agreement,revision,id,agency,supplier,org,actor,action,state,version,active,payload,fingerprint)
 SELECT h.agreement,h.revision+1,c.cid,h.agency,h.supplier,a.org,a.uid,c.op,c.next,c.v,c.av,c.data,?6
 FROM kb_staff_supplier a JOIN kb_supplier_head h ON a.org IN (h.agency,h.supplier) CROSS JOIN c
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND h.agreement=?4 AND h.revision=c.rev AND c.rev<250
 AND (h.intact OR c.op IN ('end','decline','withdraw'))
 AND (a.role='owner' OR c.op IN ('offer','message','request'))
 AND c.v=h.version+(c.op IN ('offer','import'))
 AND c.av=iif(c.op='sign' AND c.next='active',h.version,h.active)
 AND CASE c.op
  WHEN 'withdraw' THEN h.state='invited' AND a.org=h.inviter
  WHEN 'decline' THEN h.state='invited' AND a.org<>h.inviter
  WHEN 'join' THEN h.state='invited' AND a.org<>h.inviter
       AND json_extract(c.data,'$.publicKey')<>json_extract(h.invite,'$.publicKey')
  WHEN 'end' THEN h.state IN ('open','requested','offered','accepted','active')
  WHEN 'message' THEN h.state IN ('open','requested','offered','accepted','active') AND h.revision<240
  WHEN 'request' THEN h.state IN ('open','active') AND a.org=h.agency AND h.version<30 AND h.revision<245
  WHEN 'offer' THEN h.state IN ('open','requested','offered','accepted','active') AND h.version<30 AND h.revision<246
  WHEN 'import' THEN h.state IN ('open','requested','offered','accepted','active') AND a.org=h.agency
    AND h.version<30 AND h.revision<246 AND EXISTS(
     SELECT 1 FROM kb_partner_contract k JOIN kb_partner p ON p.org=k.org AND p.id=k.partner
      WHERE k.org=a.org AND k.id=json_extract(c.data,'$.importID') AND k.revision=json_extract(c.data,'$.importRevision')
       AND k.archived=0 AND p.archived=0 AND p.kind=json_extract(h.invite,'$.component'))
    AND NOT EXISTS(SELECT 1 FROM kb_supplier_log old JOIN kb_supplier_head sh ON sh.agreement=old.agreement
      WHERE old.action='import' AND old.agency=a.org AND json_extract(old.payload,'$.importID')=json_extract(c.data,'$.importID')
       AND old.agreement<>h.agreement AND sh.state<>'ended')
  WHEN 'accept' THEN h.state='offered' AND EXISTS(
   SELECT 1 FROM kb_supplier_log o WHERE o.agreement=h.agreement AND o.version=h.version
    AND o.action IN ('offer','import') AND o.org<>a.org AND o.actor<>a.uid)
  WHEN 'sign' THEN h.state='accepted' AND h.agencyVerified AND h.supplierVerified
    AND EXISTS(SELECT 1 FROM kb_supplier_log k WHERE k.agreement=h.agreement AND k.version=h.version
     AND k.action='accept' AND json_extract(k.payload,'$.digest')=json_extract(c.data,'$.digest'))
    AND NOT EXISTS(SELECT 1 FROM kb_supplier_log k WHERE k.agreement=h.agreement AND k.version=h.version
     AND k.action='sign' AND k.org=a.org)
    AND (c.next='active')=EXISTS(SELECT 1 FROM kb_supplier_log k WHERE k.agreement=h.agreement
      AND k.version=h.version AND k.action='sign' AND k.org<>a.org)
  ELSE 0 END
 ON CONFLICT DO NOTHING RETURNING revision
