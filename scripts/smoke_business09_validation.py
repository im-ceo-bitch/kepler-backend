"""Local fixture only: staff authorization, server formulas, hotel gate."""
import json
from pathlib import Path
import subprocess
import tempfile
from local_runtime import local_env,local_worker,free_port
from test_identity_sql import ROOT,FIX
from smoke_business01 import owner,password
import smoke_identity as http

S='/api/admin/hotels/security/sessions'
A='/api/auth/staff'
R='/api/admin/hotels/operator-validation/v1/'
manual={"travelers":2,"includeMedina":True,"includeZiyarat":True,"cost":{
    "flightPerTraveler":750,"makkah":160,"madinah":100,"transfer":100,"ziyarat":30,
    "visa":250,"guide":150,"other":25,"commission":10,"discount":20}}
report={"currency":"USD","context":{"travelers":{"adults":2,"children":0,"infants":0}},
    "totals":{"markupRate":.25,"paymentFeeRate":.02},"components":[{"code":"flight","label":"Trusted","supplierCostUsd":100}]}

def run():
    def call(method,path,status,headers=None,body=None):
        code,v,meta=http.request(method,path,headers,body)
        assert code==status,(method,path,status,code,v)
        assert meta.get('cache-control')=='no-store'
        return v,meta
    call('POST',R+'manual-price',401,{},manual)
    _,meta=call('POST',A+'/login',200,{},dict(login=owner,password=password))
    h={'Cookie':meta['set-cookie'].split(';')[0]}
    call('POST',R+'manual-price',401,h,manual)
    reg=call('POST',S+'/register',201,h,dict(installationID='00000000-0000-4000-8000-000000000001',installationSecret='1'*43,platform='iOS',deviceName='Test'))[0]
    h['X-Iumrah-Business-Session']=reg['sessionToken']
    v=call('POST',R+'manual-price',200,h,manual)[0]
    assert v['preview'] and v['result']['totalUsd']==2526.5 and not v['result']['bookingAllowed']
    call('POST',R+'manual-price',403,dict(h,Origin='https://invalid.example'),manual)
    call('POST',R+'manual-price',422,h,dict(manual,travelers=0))
    v=call('POST',R+'booking-price',200,h,dict(bookingID='fixture-price',markupRate=0,paymentFeeRate=0,components=[dict(code='flight',supplierCostUsd=1000,label='Untrusted')]))[0]['result']
    assert v['markupRate']==.25 and v['paymentFeeRate']==.02 and v['totals']['publicTotalUsd']==1280 and v['components'][0]['label']=='Trusted'
    call('POST',R+'booking-price',404,h,dict(bookingID='missing',components=[]))
    hotel=dict(name='Hotel',city='Makkah',sources=[dict(provider='Expedia',sourceURL='https://www.expedia.com/hotel',providerHotelID='1234')],
        rooms=[dict(name=' Twin  room ',maxGuests=2)],images=[dict(provider='Expedia',sourcePageURL='https://www.expedia.com/hotel',url='https://images.trvl-media.com/1234/room.jpg',selected=True,isCover=True)])
    v=call('POST',R+'hotel-import',200,h,hotel)[0]['result']
    assert v['readyForReview'] and not v['publishAllowed'] and v['normalized']['rooms'][0]['name']=='Twin room'
    hotel['images'][0]['url']='https://trvl-media.com.example.invalid/1234/room.jpg'
    call('POST',R+'hotel-import',422,h,hotel)
    call('DELETE',S+'/current',200,h)
    call('POST',R+'manual-price',401,h,manual)
    print('PASS Business 09 authenticated staff validation, pricing, malicious input, hotel media and revocation')

if __name__=='__main__':
    with tempfile.TemporaryDirectory() as path:
        tmp=Path(path);env=local_env(tmp)
        cfg=json.loads((ROOT/'wrangler.json').read_text());cfg.pop('build')
        cfg['main']=str(ROOT/'build/index.js')
        cfg['d1_databases']=[
            dict(binding='BOOKINGS_DB',database_name='kb-local',database_id='00000000-0000-4000-8000-000000000002'),
            dict(binding='HOTELS_DB',database_name='hotels-local',database_id='00000000-0000-4000-8000-000000000001')]
        cfg['vars']=dict(KEPLER_IDENTITY_FIXTURE_MODE='local-fixtures-v1',KEPLER_BUSINESS_FIXTURE_MODE='local-fixtures-v1',
            IUMRAH_SUPERADMIN_LOGIN=owner,IUMRAH_SUPERADMIN_PASSWORD=password,IUMRAH_SESSION_SECRET='fixture-business-session-test-only-123456')
        config=tmp/'wrangler.json';config.write_text(json.dumps(cfg))
        books=tmp/'books.sql';books.write_text((FIX/'bookings-schema.sql').read_text()+'\n'+(ROOT/'migrations/business01.sql').read_text())
        hotels=tmp/'hotels.sql';hotels.write_text((FIX/'hotels-schema.sql').read_text()+"""
CREATE TABLE IF NOT EXISTS booking_tombstones(booking_id TEXT PRIMARY KEY);
INSERT INTO pilgrims(id) VALUES(1);
INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id,pricing_snapshot_json) VALUES('price','fixture-price',1,'"""+json.dumps(report)+"""');
""")
        for db,sql in [('kb-local',books),('hotels-local',hotels)]:
            subprocess.run(['wrangler','d1','execute',db,'--local','--persist-to',str(tmp/'state'),'--config',str(config),'--file',str(sql)],env=env,cwd=ROOT,check=True,stdout=subprocess.DEVNULL)
        with local_worker(ROOT,config,tmp/'state',env,free_port(),tmp/'local.log',timeout=35) as base:
            http.BASE=base
            run()
