-- For Worker use only. Do not expose this row in a public response.
SELECT s.*,c.data FROM kb_collection_current c
 JOIN kb_collection_sale s ON s.org=c.org AND s.id=c.sale
 JOIN kb_org o ON o.id=s.org AND o.legal<>'suspended'
 JOIN kb_collection_sandbox k ON k.org=s.org AND k.tenant=c.tenant AND k.enabled=1
 WHERE c.id=?1 AND length(?2)=64 AND json_extract(c.data,'$.tokenHash')=?2
