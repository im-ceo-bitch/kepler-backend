"""Local-only acceptance for the synthetic sale created by master03_sale_smoke."""
from concurrent.futures import ThreadPoolExecutor
import json
import time
import smoke_identity as http

def exercise(path, desktop, phone, colleague, revision):
    def read(url, actor, expected=200):
        status, body, headers = http.request('GET',url,actor)
        assert status==expected, ('unexpected HTTP status',status)
        assert 'no-store' in headers.get('Cache-Control','').lower(), 'sensitive response cached'
        return body

    assert http.request('GET','/__test/protected-sales',desktop)[1]['ok']
    pdf=path+'/travelers/1/pdf'
    for url in (path,pdf):
        assert read(url,dict(phone,**{'X-Local-Vault':'different'}),503)==dict(ok=False,error='DOCUMENT_VAULT_UNAVAILABLE')
        assert 'pdf' not in read(url,colleague,404)
    assert read(pdf,phone)['pdf'].startswith('JVBER')
    def check(i):
        t=time.monotonic()
        body=read(path+'/status', (desktop,phone)[i%2])
        assert body['sale']['revision']==revision
        encoded=json.dumps(body)
        assert not any(x in encoded for x in ('TEST000','family@example','998901234','Tester','JVBER','"contact"','"passport"'))
        return time.monotonic()-t
    with ThreadPoolExecutor(max_workers=4) as pool:
        times=sorted(pool.map(check,range(40)))
    print('PASS protected records, vault mismatch, ACL, no-store, 40 status reads / 4 workers, local p95 %.1f ms' % (times[37]*1000))
