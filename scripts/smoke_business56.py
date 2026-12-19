"""Only isolated workerd, synthetic files and provider events."""
import base64,hashlib,hmac,json,subprocess,tempfile,time,uuid,datetime
from pathlib import Path
from local_runtime import local_env,local_worker,free_port
from test_identity_sql import ROOT,V,INSTALL,DEVICE_SECRET
from smoke_business03 import seed
import smoke_identity as http
from concurrent.futures import ThreadPoolExecutor

services=dict(flights='flight_fixture',hotels='nuitee_fixture',transfer='transfer_fixture',guide='guide_fixture',esim='esim_fixture',visa='visa_fixture',payments='payments_fixture')
def key(p):return hashlib.sha256(('fixture-only-'+p).encode()).hexdigest()
def bridge(provider,route,expected=200,wrong=False,**fields):
    payload=dict(environment='sandbox',**fields)
    ts=str(int(time.time()))
    data=f'kepler-bridge-v1\nsandbox\n{route}\n{provider}\n{ts}\n'+json.dumps(payload)
    sig=hmac.digest(key(provider).encode(),data.encode(),'sha256')
    headers={'X-Provider':provider,'X-Timestamp':ts,'X-Signature':'bad' if wrong else base64.urlsafe_b64encode(sig).decode().rstrip('=')}
    code,value,_=http.request('POST','/internal/kepler/v1/'+route,headers,payload)
    assert code==expected,(route,provider,code,value.get('error'))
    return value
def call(path,body=None,status=200):
    headers={'Authorization':'Bearer '+V['sessionToken'],'X-Iumrah-Device-ID':INSTALL,'X-Iumrah-Device-Secret':DEVICE_SECRET}
    code,v,_=http.request('POST' if body else 'GET','/api/business/v1/'+path,headers,body)
    assert code==status,(path,code,v.get('error'))
    return v
def execute():
    bridge('catalog','status',404)
    bridge('maintenance','status',401,wrong=True)
    status=bridge('maintenance','status')
    assert status['requiresAttention'] and not status['tickFresh'] and not status['productionReady']
    base='organizations/test/ops/'
    def post(action,**data):
        body=dict(data,requestID=uuid.uuid4().hex,revision=call(base+'overview')['revision'])
        return call(base+action,body)['id']
    call('access',dict(password=V['password']))
    now=int(time.time())
    start=now+86400
    card=dict(departure='0021',capacity=50,start=start,end=start+345600,currency='USD',makkahNights=4,madinahNights=0,lines=[
        dict(code='flight_roundtrip',basis='person',cents=50000),
        dict(code='makkah_hotel',basis='roomNight',cents=10000),
        dict(code='accompaniment',basis='departure',cents=50000),
        dict(code='visa',basis='person',cents=10000),
        dict(code='esim',basis='person',cents=1500),
        dict(code='transfers',basis='vehicle',seats=3,cents=15000)])
    rate=dict(org='test',terms='q56',revision=1,tier='comfort',card=card,expires=start)
    bridge('catalog','rates',401,True,**rate)
    bridge('catalog','rates',**rate)
    bridge('catalog','rates',409,**rate)
    group=post('groups',name='Test',code='0021',capacity=50,start=start,end=card['end'],cutoff=start-60,terms='q56')
    pid=post('clients',name='Test',clientKey='test',kind='adult',language='ru',email='sample@example.invalid',reviewed=True)
    offer=post('offers',group=group,tier='comfort',people=[pid],rooms=1,mode='individual')
    booking=post('bookings',group=group,people=[pid],offer=offer,environment='production',provider='untrusted')
    jobs=call(base+'providers/'+booking)['data']
    assert {j['provider'] for j in jobs}==set(services.values())
    assert bridge('payments_fixture','claim')['job'] is None
    assert bridge('aviasales','claim')['job'] is None
    for service,provider in services.items():
        with ThreadPoolExecutor(2) as pool:
            replies=list(pool.map(lambda _:bridge(provider,'claim'),range(2)))
        taken=[r for r in replies if r['job']]
        assert len(taken)==1,(provider,replies)
        lease=taken[0]
        j=lease['job']
        assert j['environment']=='sandbox' and j['service']==service and 'email' not in json.dumps(j)
        uuid.UUID(j['booking_id'])
        event=dict(booking_id=j['booking_id'],tenant=j['tenant'],terms=j['terms'],job=j['job'],lease=lease['lease'],outcome='available',until=now+600,event=uuid.uuid4().hex,reference=uuid.uuid4().hex)
        bridge(provider,'event',409,**dict(event,tenant='wrong'))
        if service=='payments':
            assert sum(int(v['minor']) for v in j['budget'])==int(j['minor'])
            c=j['contract']
            installment=c['installments'][0]
            assert j['path']=='/v1/travel/contracts' and c['money']['amount_minor']==j['minor']
            assert sum(int(x['amount_minor']) for x in installment['shares'])==int(j['minor'])
            positions=[dict(installment_id=installment['id'],component_id=x['component_id'],original_minor=x['amount_minor'],reduced_minor='0',captured_allocated_minor=x['amount_minor'],credit_required_minor='0',due_minor='0') for x in installment['shares']]
            travel=dict(contract=dict(request=c),positions=positions,installments=[dict(installment_id=installment['id'],confirmed_captured_minor=j['minor'],unallocated_minor='0',active_intent_id=None)])
            event.update(travel=travel,outcome='allocated',currency='USD',minor=j['minor'],due='0',credit_required='0',unallocated='0')
            bridge(provider,'event',409,**dict(event,travel=dict(travel,positions=positions[:-1])))
            bridge(provider,'event',409,**dict(event,minor='1'))
            bridge(provider,'event',409,**dict(event,outcome='draft'))
        bridge(provider,'event',**event)
        assert bridge(provider,'event',**event)['replay']
        bridge(provider,'event',409,**dict(event,reference='different'))
    post('transition',id=booking,status='confirmed')
    assert call(base+'bookings')['data'][-1]['status']=='confirmed'
    obs=dict(origin='TAS',destination='JED',flight='TEST01',amount=50000,currency='USD',observed=now,date=str(datetime.datetime.fromtimestamp(start,datetime.timezone.utc).date()))
    for source in ('aviasales','ignav','centrum','uzbekistan','flynas'):
        assert bridge(source,'observe',**obs)['bookingAllowed'] is False
        bridge(source,'observe',400,**dict(obs,destination='TAS'))
    bridge('ignav','observe',**dict(obs,observed=now-1,amount=1))
    view=bridge('catalog','monitor',origin='TAS',destination='JED',date=obs['date'])
    assert not view['bookingAllowed'] and len(view['observations'])==5 and min(r['amount'] for r in view['observations'])==50000
    for _ in range(2):
        bridge('maintenance','tick')
        assert bridge('maintenance','archive',org='test',file='synthetic')['verified']
    bridge('maintenance','archive',404,org='empty',file='synthetic')
    status=bridge('maintenance','status')
    assert status['tickFresh'] and not status['productionReady'] and set(status['pending'])=={'review','overdue','held'}
    print('PASS signed status on three D1 and two R2 bindings')
    print('PASS gateway: 7 jobs, concurrent claim, provider pins, receipt, replay, amount, confirmation, 5 observations, tick, R2')
if __name__=='__main__':
    with tempfile.TemporaryDirectory() as work:
        tmp=Path(work)
        env=local_env(tmp)
        config=tmp/'wrangler.json'
        cfg=json.loads((ROOT/'wrangler.json').read_text())
        cfg.pop('build')
        cfg['main']=str(ROOT/'build/index.js')
        cfg['d1_databases']=[dict(binding=k,database_name='local-'+str(i),database_id='00000000-0000-4000-8000-00000000000'+str(i)) for i,k in enumerate(['HOTELS_DB','FLIGHTS_DB','BOOKINGS_DB'],1)]
        cfg['r2_buckets']=[dict(binding='PASSPORTS',bucket_name='test-passports'),dict(binding='HOTELS_MEDIA',bucket_name='test-media')]
        accounts={k:dict(account=str(uuid.uuid4()),partner=str(uuid.uuid4())) for k in 'flight_roundtrip makkah_hotel accompaniment visa esim transfers payment2 margin support9'.split()}
        accounts['collection']=str(uuid.uuid4())
        cfg['vars']=dict(KEPLER_IDENTITY_FIXTURE_MODE='local-fixtures-v1',KEPLER_BUSINESS_FIXTURE_MODE='local-fixtures-v1',KEPLER_GATEWAY='sandbox-v1',KEPLER_SANDBOX_ROUTES=json.dumps(dict(tenants=dict(test='tenant1'),providers=services,accounts=dict(test=accounts))))
        for p in list(services.values())+['maintenance','catalog','aviasales','ignav','centrum','uzbekistan','flynas']:
            cfg['vars']['KB_KEY_'+p.upper()]=key(p)
        config.write_text(json.dumps(cfg))
        sql=tmp/'seed.sql'
        seed(sql)
        for i in [1,2,3]:
            text=sql.read_text()+'\n'+(ROOT/'migrations/business05.sql').read_text()+"\nINSERT INTO kb_files VALUES('test','synthetic','YWJj');" if i==1 else (ROOT/'migrations/business06.sql').read_text()
            if i==1:text+='\n'+(ROOT/'migrations/business07.sql').read_text()
            if i==3:text=(ROOT/'migrations/baseline/BOOKINGS_DB.sql').read_text()+'\n'+(ROOT/'migrations/business01.sql').read_text()
            sql.write_text(text)
            subprocess.run(['wrangler','d1','execute','local-'+str(i),'--local','--persist-to',str(tmp/'state'),'--config',str(config),'--file',str(sql)],env=env,cwd=ROOT,check=True,stdout=subprocess.DEVNULL)
        with local_worker(ROOT,config,tmp/'state',env,free_port(),tmp/'local.log',timeout=40) as http.BASE:execute()
