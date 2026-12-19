"""Only synthetic accounts in temporary local Wrangler D1."""
import json, hashlib, sqlite3, tempfile, subprocess
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from local_runtime import local_env,local_worker,free_port
from test_identity_sql import ROOT,FIX,V,fixture_data,INSTALL,DEVICE_SECRET,PAST
import smoke_identity as http

def seed(path):
    db=sqlite3.connect(':memory:')
    fixture_data(db)
    for n,pid in enumerate([123456,654321]):
        email=f'user{n}@example.invalid'
        db.execute('INSERT INTO iumrah_client_account_emails VALUES(?,?,?,?,?)',(pid,email,email,PAST,PAST))
        db.execute('INSERT INTO iumrah_accounts(pilgrim_id,password_salt,password_hash,password_iterations,activated_at,password_updated_at) VALUES(?,?,?,?,?,?)',(pid,V['salt'],V['passwordDigest'],V['iterations'],PAST,PAST))
    db.execute('INSERT INTO iumrah_client_devices(id,pilgrim_id,installation_id,secret_hash,created_at,first_seen_at,last_seen_at,is_primary) VALUES(?,?,?,?,?,?,?,1)',('dev2',654321,INSTALL+'b',hashlib.sha256(DEVICE_SECRET.encode()).hexdigest(),PAST,PAST,PAST))
    db.execute("INSERT INTO iumrah_client_session_bindings(session_id,token_hash,pilgrim_id,device_id,created_at,last_seen_at) SELECT 'binding2',token_hash,pilgrim_id,'dev2',?,? FROM iumrah_account_sessions WHERE pilgrim_id=654321",(PAST,PAST))
    sql=(FIX/'hotels-schema.sql').read_text()+'\n'
    for table in 'pilgrims iumrah_accounts iumrah_client_account_emails iumrah_account_sessions iumrah_client_devices iumrah_client_session_bindings'.split():
        sql+='\n'.join(x for x in db.iterdump() if x.startswith(f'INSERT INTO "{table}"'))+'\n'
    path.write_text(sql+(ROOT/'migrations/business02.sql').read_text())
    db.close()

def run():
    def call(n,path,body=None,status=200,verb=None):
        headers={'Authorization':'Bearer '+[V['sessionToken'],'other-fixture-token'][n],'X-Iumrah-Device-ID':INSTALL+('b' if n else ''),'X-Iumrah-Device-Secret':DEVICE_SECRET}
        code,v,_=http.request(verb or ('GET' if body is None else 'POST'),'/api/business/v1/'+path,headers,body)
        assert code in (status if isinstance(status,tuple) else (status,)),(path,code,v.get('error'))
        return v
    org='organizations'
    call(0,org,None,403)
    call(0,'access',dict(password='wrongpass'),403)
    for i in (0,1):
        assert call(i,'access',dict(password=V['password']))['account']['uid']
    create=dict(name='Test',slug='test-org',requestID='unique-request-01234',legal='verified')
    a=call(0,org,create)['items'][0]
    assert a['legal']=='unverified' and call(0,org,create)['items']==[a]
    call(0,org,dict(create,name='Changed'),409)
    call(1,org,dict(create,slug='TEST-ORG'),409)
    call(1,org,dict(create,slug='other'))
    base=org+'/'+a['id']
    draft=base+'/draft'
    setup=dict(version=0,draft=dict(name='Draft',country='UZ',family=True,capacity='20'))
    call(1,draft,setup,409,'PUT')
    call(0,draft,dict(setup,draft=dict(setup['draft'],legal='verified')),400,'PUT')
    assert call(0,draft,setup,200,'PUT')['items'][0]['version']==1
    call(0,draft,setup,409,'PUT')
    assert call(0,draft)['items'][0]['payload']==setup['draft']
    call(0,draft,dict(setup,version=1),200,'PUT')
    edit=dict(name='New',slug='new-org',version=1)
    call(1,base,edit,409,'PATCH')
    call(1,base+'/team',None,403)
    data=dict(role='viewer',email='user1@example.invalid')
    call(0,base+'/invites',dict(data,role='owner'),400)
    def invite():
        v=call(0,base+'/invites',data)
        return base+'/team/'+v['items'][0]['id'],dict(token=v['invitationToken'])
    target,token=invite()
    call(0,target+'/revoke',dict(version=1))
    call(1,'accept',token,409)
    target,token=invite()
    call(0,'accept',token,409)
    with ThreadPoolExecutor(2) as pool:
        results=list(pool.map(lambda _:call(1,'accept',token,(200,409)),range(2)))
        assert sum(r['ok'] for r in results)==1
    assert len(call(1,org)['items'])==2
    call(1,base,edit,409,'PATCH')
    call(0,target,dict(role='admin',version=2),200,'PATCH')
    call(1,base,edit,200,'PATCH')
    call(0,base,edit,409,'PATCH')
    call(0,target+'/revoke',dict(version=3))
    assert len(call(1,org)['items'])==1
    call(1,base,dict(edit,version=2),409,'PATCH')
    for _ in range(4):call(1,'access',dict(password='incorrect'),403)
    call(1,'access',dict(password=V['password']),429)
    print('PASS organization HTTP, concurrent redemption, permissions, versioning, rate limit')

if __name__=='__main__':
    with tempfile.TemporaryDirectory() as tmp:
        tmp=Path(tmp)
        env=local_env(tmp)
        cfg=json.loads((ROOT/'wrangler.json').read_text())
        cfg.pop('build')
        cfg['main']=str(ROOT/'build/index.js')
        cfg['d1_databases']=[dict(binding='HOTELS_DB',database_name='kb-local',database_id='00000000-0000-4000-8000-000000000001')]
        cfg['vars']=dict(KEPLER_IDENTITY_FIXTURE_MODE='local-fixtures-v1',KEPLER_BUSINESS_FIXTURE_MODE='local-fixtures-v1')
        config=tmp/'wrangler.json'
        config.write_text(json.dumps(cfg))
        sql=tmp/'seed.sql'
        seed(sql)
        subprocess.run(['wrangler','d1','execute','kb-local','--local','--persist-to',str(tmp/'state'),'--config',str(config),'--file',str(sql)],env=env,cwd=ROOT,check=True,stdout=subprocess.DEVNULL)
        with local_worker(ROOT,config,tmp/'state',env,free_port(),tmp/'local.log',timeout=35) as base:
            http.BASE=base
            run()
