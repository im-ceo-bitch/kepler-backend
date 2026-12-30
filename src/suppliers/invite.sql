-- A targeted invitation is delivered directly to a registered legal entity.
-- Resolve the slug and bind both owners in this one statement, not on a client.
WITH input AS (SELECT json_extract(?4,'$.id') id,json_extract(?4,'$.action') action,
 json_extract(?4,'$.targetSlug') target,json_extract(?4,'$.side') side),
 pair AS (
 SELECT x.*,a.org,a.uid,iif(side='agency',a.org,c.id) buyer,iif(side='agency',c.id,a.org) seller
 FROM input x JOIN kb_supplier_actor a ON a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role='owner'
 JOIN kb_supplier_company c ON c.slug=x.target AND c.enabled=1 AND c.id<>a.org AND c.owner<>a.uid
 WHERE x.action='invite' AND x.side IN ('agency','supplier')
 )
INSERT INTO kb_supplier_log(agreement,revision,id,agency,supplier,org,actor,action,state,version,active,payload,fingerprint)
 SELECT p.id,1,p.id,p.buyer,p.seller,p.org,p.uid,'invite','invited',0,0,
  json_object('title',json_extract(?4,'$.title'),'component',json_extract(?4,'$.component'),
    'publicKey',json_extract(?4,'$.publicKey'),
    'agency',json_object('id',a.id,'owner',a.owner,'name',a.name,'slug',a.slug),
    'supplier',json_object('id',s.id,'owner',s.owner,'name',s.name,'slug',s.slug)),?5
 FROM pair p JOIN kb_supplier_company a ON p.buyer=a.id JOIN kb_supplier_company s ON p.seller=s.id
 WHERE NOT EXISTS(SELECT 1 FROM kb_supplier_log WHERE agreement=p.id)
 AND NOT EXISTS(SELECT 1 FROM kb_partner_contract WHERE org=p.buyer AND id=p.id)
 AND (SELECT count(*) FROM kb_supplier_log WHERE org=p.org AND action='invite' AND created>unixepoch()-86400)<50
 AND NOT EXISTS(SELECT 1 FROM kb_supplier_head h WHERE h.agency=p.buyer AND h.supplier=p.seller
  AND h.state='invited' AND json_extract(h.invite,'$.title')=json_extract(?4,'$.title')
  AND json_extract(h.invite,'$.component')=json_extract(?4,'$.component'))
 ON CONFLICT DO NOTHING RETURNING revision
