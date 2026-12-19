"""Local synthetic operations tests. No live service calls."""
import time,base64,uuid,json,tempfile,subprocess
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from local_runtime import local_env,local_worker,free_port
from test_identity_sql import ROOT,V,INSTALL,DEVICE_SECRET
from smoke_business02 import seed as seed_accounts
import smoke_identity as http

def seed(path):
    seed_accounts(path)
    with path.open('a') as f:
        f.write('\n'+(ROOT/'migrations/business03.sql').read_text())
        f.write('\n'+(ROOT/'migrations/business04.sql').read_text())
        f.write("""
INSERT INTO kb_people VALUES('owner',123456);
INSERT INTO kb_org(id,owner,request_key,initial_hash,name,slug,legal) VALUES('test','owner','a','a','Example','example','verified');
INSERT INTO kb_org(id,owner,request_key,initial_hash,name,slug) VALUES('empty','owner','b','b','Other','other');
INSERT INTO kb_ops VALUES('test',1,'{"groups":{"g":{"id":"g","capacity":3}},"bookings":{"expired":{"id":"expired","group":"g","people":["z"],"status":"held","until":10},"pending":{"id":"pending","group":"g","people":["p"],"status":"held","until":4102444800,"snapshot":{"terms":"q1","offer":"test-offer","price":{"total":12345,"currency":"USD"},"start":1,"end":2}},"missing":{"id":"missing","group":"g","people":["y"],"status":"held","until":4102444800,"snapshot":{"terms":"q2"}}},"documents":{"doc":{"id":"doc","booking":"pending","client":"p","status":"approved"}}}',unixepoch());
INSERT INTO kb_evidence VALUES('test','pending','fixture-only','q1',12345,'USD',4102444800,1);
""")

def run():
    def call(n,path,body=None,status=200):
        headers={'Authorization':'Bearer '+[V['sessionToken'],'other-fixture-token'][n],'X-Iumrah-Device-ID':INSTALL+('b' if n else ''),'X-Iumrah-Device-Secret':DEVICE_SECRET}
        code,v,_=http.request('GET' if body is None else 'POST','/api/business/v1/'+path,headers,body)
        assert code in (status if isinstance(status,tuple) else (status,)),(path,code,v.get('error'))
        return v
    for i in (0,1):call(i,'access',dict(password=V['password']))
    path='organizations/test/ops/'
    for rev,state in enumerate(['confirmed','documents_ready','traveling','completed'],1):
        call(0,path+'transition',dict(id='pending',status=state,revision=rev,requestID=uuid.uuid4().hex))
    assert call(0,path+'bookings')['data'][0]['status']=='expired'
    assert call(0,path+'transition',dict(id='missing',status='confirmed',revision=5,requestID=uuid.uuid4().hex),409)['error']=='EVIDENCE_REQUIRED'
    path='organizations/empty/ops/'
    def read(k):return call(0,path+k)['data']
    def post(k,expected=200,**data):
        v=call(0,path+k,dict(data,revision=call(0,path+'overview')['revision'],requestID=uuid.uuid4().hex),expected)
        return v.get('id')
    assert read('overview')['nextDeparture'] is None
    now=int(time.time())
    g=post('groups',name='Safa Comfort',code='#0021',capacity=50,start=now+7200,end=now+86400,cutoff=now+3600,terms='terms-v1')
    def person(i):
        return post('clients',name='Test '+str(i),clientKey=str(i),kind='adult',language='ru',reviewed=True,email='user1@example.invalid' if i==43 else f'test{i}@example.invalid')
    people=[person(i) for i in range(51)]
    post('bookings',409,group=g,people=people[:1]*2)
    post('bookings',group=g,people=people[:43])
    assert read('groups')[0]['occupied']==43
    body=dict(group=g,people=people[43:45],revision=call(0,path+'overview')['revision'],requestID=uuid.uuid4().hex)
    booking=call(0,path+'bookings',body)['id']
    assert call(0,path+'bookings',body)['replayed']
    call(0,path+'bookings',dict(body,people=people[46:]),409)
    assert read('groups')[0]['occupied']==45 and len(read('roster/'+g))==45
    history=read('history/'+people[43])
    assert len(history)==1 and 'people' not in history[0] and history[0]['id']==booking
    def invite():
        r=call(0,path+'invite',dict(booking=booking,client=people[43],revision=call(0,path+'overview')['revision'],requestID=uuid.uuid4().hex))
        return dict(booking=booking,client=people[43],token=r['token'])
    ticket=invite()
    post('withdraw',booking=booking,client=people[43])
    call(1,path+'participate',ticket,403)
    ticket=invite()
    call(0,path+'participate',ticket,403)
    call(1,path+'participate',dict(ticket,token=g),403)
    call(1,path+'participate',dict(ticket,client=people[44]),403)
    assert call(1,path+'participate',ticket)=={'ok':True,'accepted':True}
    call(1,path+'participate',ticket,403)
    assert sum(x['accepted'] for x in read('roster/'+g))==1
    call(1,path+'roster/'+g,None,403)
    post('transition',403,id=booking,status='confirmed',paid=True)
    post('documents',409,booking=booking,client=people[0],label='Visa')
    doc=post('documents',booking=booking,client=people[43],label='Visa')
    data=base64.urlsafe_b64encode(b'%PDF-1.4 synthetic fixture %%EOF').decode().rstrip('=')
    post('upload',400,id=doc,content='wrong')
    post('upload',id=doc,content=data)
    assert call(0,path+'files/'+doc)['content']==data
    call(1,path+'files/'+doc,None,403)
    call(0,'organizations/test/ops/files/'+doc,None,404)
    post('review',id=doc,status='approved')
    assert not read('bookings')[1]['documentsReady']
    task=post('tasks',title='Verify seats',due=now+600,group=g)
    assert read('calendar')[0]['id']==task
    post('complete',id=task)
    assert read('overview')['openTasks']==0
    post('read',id=read('notifications')[0]['id'])
    assert read('notifications')[0]['read']
    post('bookings',group=g,people=people[45:49])
    rev=call(0,path+'overview')['revision']
    with ThreadPoolExecutor(2) as pool:
        both=list(pool.map(lambda p:call(0,path+'bookings',dict(requestID=uuid.uuid4().hex,revision=rev,people=[p],group=g),(200,409)),people[49:]))
    assert sum(v['ok'] for v in both)==1 and read('groups')[0]['occupied']==50
    post('bookings',409,group=g,people=people[49:])
    post('transition',id=booking,status='cancelled')
    assert read('groups')[0]['occupied']==48
    invitation=call(0,'organizations/empty/invites',dict(role='viewer',email='user1@example.invalid'))
    call(1,'accept',dict(token=invitation['invitationToken']))
    assert call(1,path+'overview')['data']['occupied']==48
    for key in ['clients','bookings','files/'+doc]:call(1,path+key,None,403)
    call(0,'organizations/empty/team/'+invitation['items'][0]['id']+'/revoke',dict(version=2))
    call(1,path+'overview',None,403)
    print('PASS 43 -> 45 -> 49 -> 50 -> 48, repeat, conflict, expiry, isolation, CRM, documents, tasks, notifications, evidence')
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
