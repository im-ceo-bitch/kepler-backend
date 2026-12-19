"""Local worker verification only. Requires compiled build and local Wrangler."""
import json
from pathlib import Path
import subprocess
import tempfile
import time
import uuid
from local_runtime import local_env,local_worker,free_port
from test_identity_sql import ROOT,V,INSTALL,DEVICE_SECRET
from smoke_business03 import seed as seed_operations
import smoke_identity as http

def run():
    def call(n,method,path,body=None,status=200):
        h={'Authorization':'Bearer '+[V['sessionToken'],'other-fixture-token'][n],
           'X-Iumrah-Device-ID':INSTALL+('b' if n else ''),'X-Iumrah-Device-Secret':DEVICE_SECRET}
        code,value,_=http.request(method,'/api/business/v1/'+path,h,body)
        assert code==status,(path,code,value)
        return value
    for n in (0,1):call(n,'POST','access',{'password':V['password']})
    route='organizations/empty/planning'
    assert call(0,'GET',route)['products']==[]
    call(1,'GET',route,status=403)
    c=uuid.uuid4().hex.upper()
    id=str(uuid.UUID(c)).upper()
    now=time.time()-978307200
    product=dict(id=id,revision=0,updatedAt=now,archived=False,name='Safa Comfort',source='own',category='Comfort',origin='Tashkent',makkahNights=7,madinahNights=3,flightPlan='Flight',makkahHotelPlan='Hotel',madinahHotelPlan='Hotel',transportPlan='Bus',visaPlan='Visa',guidePlan='Guide',inclusions='Travel',conditions='Cancellation policy',currency='USD',targetPrice='1500')
    payload=dict(expectedRevision=0,plan=product)
    reply=call(0,'PUT',route+'/product/'+id,payload)
    product=reply['plan']
    assert product['revision']==1
    call(0,'PUT',route+'/product/'+id,payload,status=409)
    call(1,'PUT',route+'/product/'+id,payload,status=403)
    trip=str(uuid.uuid4()).upper()
    room=dict(single=0,twin=25,triple=0,quad=0)
    departure=dict(id=trip,revision=0,updatedAt=now,archived=False,product=product,name='December departure',startDate=now+86400*30,endDate=now+86400*40,salesDeadline=now+86400*20,minimum=10,maximum=50,targetPrice='1500',flightResource='Flight',hotelResource='Rooms',transferResource='Bus',visaResource='Visa',guideResource='Guide',responsibleRole='Operator',directSales=True,capacityPlan=dict(makkah=room,madinah=room,vehicles=[dict(id=str(uuid.uuid4()).upper(),count=2,seats=25)],flightSeats=50,returnSeats=50))
    reply=call(0,'PUT',route+'/departure/'+trip,dict(expectedRevision=0,plan=departure))
    assert reply['validation']['readyForReview'] and not reply['validation']['bookingAllowed']
    assert len(call(0,'GET',route)['departures'])==1
    assert call(0,'GET','organizations/test/planning')['departures']==[]
    print('PASS Business 09 org planning, date/capacity validation, revision, cross-org and role isolation')

if __name__=='__main__':
    with tempfile.TemporaryDirectory() as tmp:
        tmp=Path(tmp)
        env=local_env(tmp)
        cfg=json.loads((ROOT/'wrangler.json').read_text());cfg.pop('build')
        cfg['main']=str(ROOT/'build/index.js')
        cfg['d1_databases']=[dict(binding='HOTELS_DB',database_name='kb-local',database_id='00000000-0000-4000-8000-000000000001')]
        cfg['vars']=dict(KEPLER_IDENTITY_FIXTURE_MODE='local-fixtures-v1',KEPLER_BUSINESS_FIXTURE_MODE='local-fixtures-v1')
        config=tmp/'wrangler.json';config.write_text(json.dumps(cfg))
        sql=tmp/'seed.sql';seed_operations(sql)
        with sql.open('a') as f:f.write('\n'+(ROOT/'migrations/business09.sql').read_text())
        subprocess.run(['wrangler','d1','execute','kb-local','--local','--persist-to',str(tmp/'state'),'--config',str(config),'--file',str(sql)],env=env,cwd=ROOT,check=True,stdout=subprocess.DEVNULL)
        with local_worker(ROOT,config,tmp/'state',env,free_port(),tmp/'local.log',timeout=35) as base:
            http.BASE=base
            run()
