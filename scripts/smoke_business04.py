"""Local Worker pricing flow with synthetic supplier and payment changes."""
import json,time,uuid,tempfile,subprocess
from pathlib import Path
from local_runtime import local_env,local_worker,free_port
from test_identity_sql import ROOT,V,INSTALL,DEVICE_SECRET
from smoke_business03 import seed
import smoke_identity as http

def run():
    with tempfile.TemporaryDirectory() as work:
        tmp=Path(work)
        env=local_env(tmp)
        config=tmp/'wrangler.json'
        cfg=json.loads((ROOT/'wrangler.json').read_text())
        cfg.pop('build')
        cfg['main']=str(ROOT/'build/index.js')
        cfg['d1_databases']=[dict(binding='HOTELS_DB',database_name='kb-local',database_id='00000000-0000-4000-8000-000000000001')]
        cfg['vars']=dict(KEPLER_IDENTITY_FIXTURE_MODE='local-fixtures-v1',KEPLER_BUSINESS_FIXTURE_MODE='local-fixtures-v1')
        config.write_text(json.dumps(cfg))
        sql=tmp/'seed.sql'
        seed(sql)
        def apply(text):
            sql.write_text(text)
            subprocess.run(['wrangler','d1','execute','kb-local','--local','--persist-to',str(tmp/'state'),'--config',str(config),'--file',str(sql)],env=env,cwd=ROOT,check=True,stdout=subprocess.DEVNULL)
        now=int(time.time())
        start=now+86400
        card=dict(departure='0021',capacity=50,start=start,end=start+345600,currency='USD',makkahNights=4,madinahNights=0,lines=[
            dict(code='flight_roundtrip',basis='person',cents=50000),
            dict(code='makkah_hotel',basis='roomNight',cents=10000),
            dict(code='accompaniment',basis='departure',cents=50000),
            dict(code='transfers',basis='vehicle',seats=3,cents=15000)])
        apply(sql.read_text()+f"\nINSERT INTO kb_rates VALUES('test','terms-v1','comfort',1,{start},'{json.dumps(card)}');")
        base='organizations/test/ops/'
        def server():
            return local_worker(ROOT,config,tmp/'state',env,free_port(),tmp/'local.log',timeout=40)
        def call(path,body=None,status=200,n=0):
            headers={'Authorization':'Bearer '+[V['sessionToken'],'other-fixture-token'][n],'X-Iumrah-Device-ID':INSTALL+('b' if n else ''),'X-Iumrah-Device-Secret':DEVICE_SECRET}
            code,v,_=http.request('GET' if body is None else 'POST','/api/business/v1/'+path,headers,body)
            assert code==status,(path,code,v.get('error'))
            return v
        def post(path,expected=200,**args):
            body=dict(requestID=uuid.uuid4().hex,revision=call(base+'overview')['revision'],**args)
            return call(base+path,body,expected)
        with server() as http.BASE:
            for i in (0,1):call('access',dict(password=V['password']),n=i)
            group=post('groups',name='Safa',code='0021',capacity=50,start=start,end=card['end'],cutoff=start-3600,terms='terms-v1')['id']
            ids=[post('clients',name='Test '+str(i),clientKey=str(i),kind='adult',language='ru',email=f'p{i}@example.invalid',reviewed=True)['id'] for i in range(4)]
            req=dict(group=group,people=ids[:2],tier='comfort',rooms=1,mode='individual')
            assert post('offers',409,**req,total=1)['error']=='SERVER_PRICE_ONLY'
            post('offers',409,**dict(req,tier='luxury'))
            first=post('offers',**req)['id']
            second=post('offers',previous=first,**req)['id']
            offers=call(base+'offers')['data']
            price=offers[-1]['price']
            assert offers[0]['state']=='superseded' and offers[-1]['version']==2
            assert price['total']==200000 and price['perPerson']==100000,price
            def public_only(value):
                if isinstance(value,dict):
                    assert not set(value).intersection({'supplier','margin','cost','markup','internal','estimatedMargin','componentMargin','markupPercent'})
                    for v in value.values():public_only(v)
                if isinstance(value,list):
                    for v in value:public_only(v)
            public_only(offers)
            assert call(base+'margin/'+second)['data']['supplier']==157000
            inv=call('organizations/test/invites',dict(email='user1@example.invalid',role='operator'))
            call('accept',dict(token=inv['invitationToken']),n=1)
            call(base+'offers',n=1)
            call(base+'margin/'+second,status=403,n=1)
            post('bookings',409,group=group,people=ids[:2],offer=first)
            post('bookings',409,group=group,people=ids[2:],offer=second)
            booked=post('bookings',group=group,people=ids[:2],offer=second)['id']
            next_req=dict(req,people=ids[2:],mode='group')
            old=post('offers',**next_req)['id']
            discarded=post('offers',**next_req)['id']
            post('void-offer',id=discarded)
            post('bookings',409,group=group,people=ids[2:],offer=discarded)
        card['lines'][0]['cents']=70000
        apply(f"""UPDATE kb_rates SET revision=2,data='{json.dumps(card)}' WHERE org='test';
INSERT INTO kb_evidence VALUES('test','{booked}','pay-04','terms-v1',1,'USD',{start},1);""")
        with server() as http.BASE:
            assert post('bookings',409,group=group,people=ids[2:],offer=old)['error']=='REPRICE_REQUIRED'
            assert post('transition',409,id=booked,status='confirmed')['error']=='PRICE_MISMATCH'
            post('offers',previous=old,**next_req)
            assert call(base+'offers')['data'][-1]['price']['total']>price['total']
        apply(f"UPDATE kb_evidence SET amount={price['total']} WHERE reference='pay-04';")
        with server() as http.BASE:
            post('transition',id=booked,status='confirmed')
            b=call(base+'bookings')['data'][-1]
            assert b['snapshot']['price']==price and b['status']=='confirmed'
        print('PASS Business04 quote, visibility, versioning, changed rate, frozen terms, payment matching')
if __name__=='__main__':run()
