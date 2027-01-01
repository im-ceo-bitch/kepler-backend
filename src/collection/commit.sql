-- The Worker supplies ?5 from a verified, pinned Kepler response. These
-- guards recheck lease, sale/version, admission, uniqueness, arithmetic,
-- bank reference, and funds in the same write as both journal entries.
WITH c AS (
 SELECT json_extract(?5,'$.id') id,json_extract(?5,'$.tenant') tenant,
  json_extract(?5,'$.intent') intent,json_extract(?5,'$.revision') rev,
  json_extract(?5,'$.status') state,json_extract(?5,'$.amountMinor') amount,
  json_extract(?5,'$.onlineMinor') online,json_extract(?5,'$.refundedMinor') refunded,
  json_extract(?5,'$.bankReference') ref,json_extract(?5,'$.tokenHash') token,
  json_extract(?5,'$.session') session,json_extract(?5,'$.expiresAt') expiry
)
INSERT INTO kb_collection_log(org,sale,actor,id,revision,command,fingerprint,
 tenant,intent,bind_intent,status,amount,online,refunded,delta,statement,data)
SELECT a.org,a.id,a.uid,c.id,c.rev,?6,?7,c.tenant,c.intent,
 c.intent IS NOT NULL AND p.intent IS NULL,c.state,c.amount,c.online,c.refunded,
 c.online-coalesce(p.online,0)-c.refunded+coalesce(p.refunded,0),
 CASE WHEN c.online>p.online OR c.refunded>p.refunded THEN c.ref END,?5
FROM c CROSS JOIN kb_collection_permitted a LEFT JOIN kb_collection_current p ON p.org=a.org AND p.sale=a.id
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.id=?4 AND a.revision=CAST(?8 AS INTEGER)
 AND EXISTS(SELECT 1 FROM kb_collection_sandbox k WHERE k.org=a.org AND k.tenant=c.tenant AND k.enabled=1)
 AND c.rev=coalesce(p.revision,0)+1 AND length(c.id)=36 AND length(c.tenant)=36
 AND length(?6)=36 AND length(?7)>0
 AND (c.intent IS NULL OR length(c.intent)=36)
 AND typeof(c.rev)='integer' AND typeof(c.amount)='integer' AND c.amount BETWEEN 1 AND 500000000
 AND typeof(c.online)='integer' AND c.online BETWEEN 0 AND 9007199254740991
 AND typeof(c.refunded)='integer' AND c.refunded BETWEEN 0 AND c.online
 AND c.online-c.refunded<=c.amount
 -- Never recognize an unsupported refund, including the second partial
 -- refund of the same capture. A prior verified reduction cannot regress.
 AND (a.reductionMinor=0 OR (json_type(?5,'$.reducedMinor')='integer'
      AND json_extract(?5,'$.reducedMinor') BETWEEN a.reductionMinor AND a.total))
 AND c.state IN ('preparing','open','review','captured','settled','refundPending','refunded','dispute','reversed','failed')
 AND (c.state NOT IN ('open','preparing','failed','captured') OR c.online=0)
 AND (c.state NOT IN ('settled','refunded','reversed') OR c.online>=c.amount)
 AND (c.state NOT IN ('refunded','reversed') OR c.refunded>0)
 AND (c.state NOT IN ('open','captured') OR c.intent IS NOT NULL)
 AND (c.state<>'open' OR (length(c.token)=64 AND length(c.session)>0 AND typeof(c.expiry)='integer'))
 AND json_type(?5,'$.postings')='array' AND json_array_length(?5,'$.postings')<=100
 AND NOT EXISTS(SELECT 1 FROM kb_fin_event e WHERE e.org=a.org AND e.id=?6)
 AND NOT EXISTS(SELECT 1 FROM kb_cash_audit r WHERE r.org=a.org AND r.id=?6)
 AND ((p.id IS NULL AND a.canCreate=1 AND c.rev=1 AND c.state='preparing'
     AND c.amount=a.total-a.paid AND c.online=0 AND c.refunded=0 AND json_array_length(?5,'$.postings')=0)
  OR (p.id=c.id AND p.tenant=c.tenant AND a.canRefresh=1 AND c.amount=p.amount
   -- Changing the destination, original external receipts or contract
   -- requires a different sale. Allow new evidence only as an append.
   AND (p.intent IS NULL OR p.intent=c.intent)
   AND json_extract(?5,'$.host') IS json_extract(p.data,'$.host')
   AND json_extract(?5,'$.routeID') IS json_extract(p.data,'$.routeID')
   AND json_extract(?5,'$.accountID') IS json_extract(p.data,'$.accountID')
   AND json_extract(?5,'$.riskBps') IS json_extract(p.data,'$.riskBps')
   AND (json_extract(p.data,'$.plan') IS NULL OR json_extract(?5,'$.plan')=json_extract(p.data,'$.plan'))
   AND json_extract(?5,'$.contract') IS json_extract(p.data,'$.contract')
   AND json_extract(?5,'$.country') IS json_extract(p.data,'$.country')
   AND json_extract(?5,'$.external') IS json_extract(p.data,'$.external')
   AND json_array_length(?5,'$.postings')=json_array_length(p.data,'$.postings')+
      (c.online<>p.online OR c.refunded<>p.refunded)
   AND NOT EXISTS(SELECT 1 FROM json_each(p.data,'$.postings') old
     WHERE old.value IS NOT json_extract(?5,'$.postings['||old.key||']'))
   AND NOT EXISTS(SELECT 1 FROM json_each(p.data,'$.returns') old
     WHERE NOT EXISTS(SELECT 1 FROM json_each(?5,'$.returns') fresh
       WHERE json_extract(fresh.value,'$.id')=json_extract(old.value,'$.id')
        AND json_extract(fresh.value,'$.amountMinor')=json_extract(old.value,'$.amountMinor')
        AND json_extract(fresh.value,'$.kind')=json_extract(old.value,'$.kind')
        AND (old.value=fresh.value OR json_extract(fresh.value,'$.revision')>json_extract(old.value,'$.revision'))))
   AND (p.status<>'failed' OR c.state='failed')
   AND (c.state<>'preparing' OR p.status='preparing')
   AND (c.state<>'open' OR p.status IN ('preparing','open','review'))
   AND (p.status<>'captured' OR c.state NOT IN ('failed','preparing','open'))
   AND (json_extract(p.data,'$.tokenHash') IS NULL OR
     (json_extract(p.data,'$.tokenHash')=c.token AND json_extract(p.data,'$.session') IS c.session
      AND json_extract(p.data,'$.expiresAt') IS c.expiry) OR
     (c.state='open' AND json_extract(p.data,'$.expiresAt')<=unixepoch()
      AND c.token<>json_extract(p.data,'$.tokenHash') AND c.session<>json_extract(p.data,'$.session')
      AND c.expiry>unixepoch() AND NOT EXISTS(SELECT 1 FROM kb_collection_start s
         WHERE s.link=c.id AND s.session=json_extract(p.data,'$.session'))))
   AND (
    (c.online=p.online AND c.refunded=p.refunded) OR
    (a.owner=1 AND c.intent IS NOT NULL AND json_extract(?5,'$.capturedMinor')=c.amount
     AND EXISTS(SELECT 1 FROM json_each(?5,'$.postings') x
       WHERE x.key=json_array_length(p.data,'$.postings')
        AND json_extract(x.value,'$.reference')=c.ref
        AND length(json_extract(x.value,'$.statement'))=36
        AND length(json_extract(x.value,'$.sha256'))=64
        AND length(json_extract(x.value,'$.source'))>0
        AND length(json_extract(x.value,'$.occurredAt'))>0
        AND json_extract(x.value,'$.direction')=iif(c.online>p.online,'credit','debit')
        AND json_extract(x.value,'$.amountMinor')=abs(c.online-p.online-c.refunded+p.refunded))
     AND length(c.ref) BETWEEN 3 AND 80 AND c.ref NOT GLOB '*[^a-zA-Z0-9._/-]*'
     AND NOT EXISTS(SELECT 1 FROM kb_cash_book b WHERE b.org=a.org AND b.bank_ref=c.ref)
     AND (
      (c.state='settled' AND c.online>p.online AND c.refunded=p.refunded AND c.online-p.online<=a.total-a.reductionMinor-a.paid
       AND (p.online=0 AND c.online=c.amount AND c.ref='iu8.capture.'||c.intent OR
        p.online>0 AND EXISTS(SELECT 1 FROM json_each(?5,'$.returns') r
         JOIN kb_collection_log x ON x.org=a.org AND x.sale=a.id AND x.statement='iu8.dispute.'||json_extract(r.value,'$.id')
         WHERE c.ref='iu8.recovery.'||json_extract(r.value,'$.id') AND c.online-p.online=-x.delta
           AND json_extract(r.value,'$.kind')='dispute' AND json_extract(r.value,'$.status') IN ('won','recovered')))
       AND (a.request_id IS NULL OR a.requested=c.online-p.online)
       AND NOT EXISTS(SELECT 1 FROM kb_pay_pocket k WHERE k.org=a.org AND k.account='bank' AND k.currency='USD'
         AND k.units>9007199254740991-(c.online-p.online)))
      OR (c.state IN ('refunded','reversed') AND a.owner=1 AND c.refunded>p.refunded AND c.online=p.online
       AND (c.state='reversed' OR (json_type(?5,'$.reducedMinor')='integer'
            AND json_extract(?5,'$.reducedMinor') BETWEEN a.reductionMinor+c.refunded-p.refunded AND a.total))
       AND EXISTS(SELECT 1 FROM json_each(?5,'$.returns') r
          WHERE c.refunded-p.refunded=json_extract(r.value,'$.amountMinor') AND
            ((c.state='refunded' AND c.ref='iu8.refund.'||json_extract(r.value,'$.id')
              AND json_extract(r.value,'$.kind')='refund' AND json_extract(r.value,'$.status')='succeeded')
             OR (c.state='reversed' AND c.ref='iu8.dispute.'||json_extract(r.value,'$.id')
              AND json_extract(r.value,'$.kind')='dispute' AND json_extract(r.value,'$.status') IN ('debited','lost'))))
       AND c.refunded-p.refunded<=a.paid AND EXISTS(SELECT 1 FROM kb_pay_pocket k
         WHERE k.org=a.org AND k.account='bank' AND k.currency='USD'
         AND k.units-k.held>=c.refunded-p.refunded AND k.book=k.units))
     ))
   )))
ON CONFLICT DO NOTHING RETURNING revision
