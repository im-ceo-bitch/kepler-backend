#!/usr/bin/env python3
"""CI-only local workerd tests. No remote D1, no secrets or actual user data."""
import json, os, signal, sqlite3, subprocess, tempfile, time, urllib.error, urllib.request
from pathlib import Path
from test_identity_sql import ROOT, FIX, V, fixture_data, INSTALL, DEVICE_SECRET, PAST
BASE='http://127.0.0.1:8788'

def request(method,path,headers=None,body=None):
    h=dict(headers or {})
    if body is not None:h["Content-Type"]="application/json"
    req=urllib.request.Request(BASE+path,method=method,headers=h,data=json.dumps(body).encode() if body is not None else None)
    try: res=urllib.request.urlopen(req,timeout=5)
    except urllib.error.HTTPError as exc: res=exc
    with res: return res.status,json.loads(res.read()),res.headers

def main():
    env=dict(os.environ,CI='true',WRANGLER_SEND_METRICS='false')
    for name in list(env):
        if name.startswith('CLOUDFLARE_') or name.startswith('CF_'): env.pop(name,None)
    with tempfile.TemporaryDirectory(prefix='kepler-identity-') as tmp:
        tmp=Path(tmp)
        config=ROOT/'.kepler-fixture.generated.json'
        p=json.loads((ROOT/'wrangler.json').read_text());p.pop('build');p['name']='kepler-local-identity-fixtures'
        flight=json.loads((FIX/'flight-parity.json').read_text())
        p['vars']={'KEPLER_IDENTITY_FIXTURE_MODE':'local-fixtures-v1','IUMRAH_SESSION_SECRET':V['fixtureSecret'],'KEPLER_FLIGHT_FIXTURE_MODE':'local-fixtures-v1','KEPLER_FLIGHT_FIXTURE_PAYLOAD':json.dumps(flight['details'][0]['payload']),'KEPLER_FLIGHT_FIXTURE_NOW':str(flight['details'][0]['now']),'KEPLER_HOTEL_FIXTURE_MODE':'local-fixtures-v1'}
        p['d1_databases']=[{'binding':'HOTELS_DB','database_name':'kepler-fixture-hotels','database_id':'00000000-0000-4000-8000-000000000001'},{'binding':'BOOKINGS_DB','database_name':'kepler-fixture-bookings','database_id':'00000000-0000-4000-8000-000000000002'}]
        assert not config.exists();config.write_text(json.dumps(p))
        try:
            with sqlite3.connect(':memory:') as db:
                fixture_data(db)
                db.execute('INSERT INTO iumrah_accounts(pilgrim_id,password_salt,password_hash,password_iterations,activated_at,password_updated_at) VALUES(?,?,?,?,?,?)',(123456,V['salt'],V['passwordDigest'],V['iterations'],PAST,PAST))
                db.execute('INSERT INTO iumrah_client_account_emails VALUES(?,?,?,?,?)',(123456,'fixture@example.invalid','fixture@example.invalid',PAST,PAST))
                db.executescript((FIX/'flight-schema.sql').read_text())
                row=flight['recommendations'][0]['row']
                db.execute('INSERT INTO curated_flight_offers(id,source_candidate_id,outbound_origin,outbound_destination,outbound_date,airline_codes_json,airline_names_json,flight_numbers_json,itinerary_json,total_fare,per_traveler_fare,currency,traveler_count,observed_at,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)',(row['id'],'synthetic','TAS','JED',row['outbound_date'],row['airline_codes_json'],row['airline_names_json'],row['flight_numbers_json'],row['itinerary_json'],111,111,'USD',1,row['observed_at'],PAST,PAST))
                # D1 enforces foreign keys; create and populate parents first.
                order=['pilgrims','iumrah_accounts','iumrah_client_account_emails','iumrah_account_sessions','iumrah_client_devices','iumrah_client_session_bindings','curated_flight_offers']
                inserts=[]
                for table in order:
                    columns=[row[1] for row in db.execute(f'PRAGMA table_info({table})')]
                    quoted=','.join('quote("'+c+'")' for c in columns)
                    for row in db.execute(f'SELECT {quoted} FROM {table}'):
                        inserts.append(f'INSERT INTO {table} ('+','.join(columns)+') VALUES ('+','.join(row)+');')
                (tmp/'hotels.sql').write_text((FIX/'hotels-schema.sql').read_text()+'\n'+(FIX/'flight-schema.sql').read_text()+'\n'+(FIX/'hotel-catalog-schema.sql').read_text()+'\n'+'\n'.join(inserts)+'\n'+"INSERT INTO hotels(id,slug,name,city,stars,status) VALUES('fixture-hotel','fixture-hotel','Fixture Hotel','Mecca',5,'published');\nINSERT INTO hotel_price_cache(hotel_id,nightly_price_usd,provider,status) VALUES('fixture-hotel',100,'expedia','stale');\nINSERT INTO hotel_price_overrides(hotel_id,nightly_price_usd) VALUES('fixture-hotel',90);\nINSERT INTO primary_hotels(city,star_category,position,hotel_id) VALUES('Mecca',5,1,'fixture-hotel');\nINSERT INTO hotel_room_categories(id,hotel_id,category,display_name,max_guests,bed_configuration,position) VALUES('fixture-hotel:DOUBLE','fixture-hotel','DOUBLE','Double Room',2,'1 King Bed',1);\nINSERT INTO hotel_sources(id,hotel_id,provider,source_url) VALUES('fixture-src','fixture-hotel','booking','https://example.invalid/hotel');\nINSERT INTO flight_calendar_fares VALUES('fixture-out','TAS','JED',NULL,NULL,'a2-c0-s0-l0','economy','2099-01-02',NULL,400,200,'USD','2099-01-01','2099-01-01','2099-01-10');\nINSERT INTO flight_calendar_fares VALUES('fixture-back','JED','TAS',NULL,NULL,'a2-c0-s0-l0','economy','2099-01-09',NULL,400,200,'USD','2099-01-01','2099-01-01','2099-01-10');\n")
            (tmp/'bookings.sql').write_text((FIX/'bookings-schema.sql').read_text()+'\nINSERT INTO staff_recovery_state(id,credential_version) VALUES(1,2);\n')
            for name in ['hotels','bookings']:
                subprocess.run(['wrangler','d1','execute','kepler-fixture-'+name,'--local','--persist-to',str(tmp/'state'),'--config',str(config),'--file',str(tmp/(name+'.sql'))],cwd=ROOT,env=env,check=True,timeout=90)
            with (tmp/'worker.log').open('w') as log:
                proc=subprocess.Popen(['wrangler','dev','--local','--ip','127.0.0.1','--port','8788','--persist-to',str(tmp/'state'),'--config',str(config)],cwd=ROOT,env=env,stdout=log,stderr=subprocess.STDOUT,start_new_session=True)
                try:
                    for _ in range(120):
                        if proc.poll() is not None: raise RuntimeError('local workerd stopped')
                        try:
                            if request('GET','/__kepler/health')[0]==200:break
                        except (OSError,ValueError):pass
                        time.sleep(1)
                    else:raise RuntimeError('local workerd did not start')
                    package='/api/package/client/account';hotel='/api/catalog/hotels/client/account';web='/api/account';staff='/api/auth/staff'
                    auth={'Authorization':'Bearer '+V['sessionToken']};wc={'Cookie':'iumrah_account_session='+V['sessionToken']};sc={'Cookie':'iumrah_staff_session='+V['staffToken']}
                    checks=[('GET',package+'/session',{},401,'ACCOUNT_SESSION_REQUIRED'),('GET',hotel+'/session',{},401,'ACCOUNT_AUTH_REQUIRED'),('GET',package+'/session',{'Authorization':'Bearer unknown'},401,'ACCOUNT_SESSION_INVALID'),('GET',hotel+'/session',{'Authorization':'Bearer unknown'},401,'ACCOUNT_SESSION_EXPIRED'),('GET',package+'/session',auth,200,None),('GET',hotel+'/session',auth,200,None),('GET',web+'/session',wc,200,None),('GET',staff+'/session',sc,200,None),('GET',staff+'/session',{'Cookie':'iumrah_staff_session=forged'},401,None),('POST',web+'/logout',{**wc,'Origin':'https://cross-site.invalid'},403,'ORIGIN_NOT_ALLOWED'),('POST',staff+'/logout',{'Origin':'https://cross-site.invalid'},403,'ORIGIN_NOT_ALLOWED'),('GET',package+'/logout',auth,405,'METHOD_NOT_ALLOWED'),('POST',package+'/apple/sign-in',{},405,'METHOD_NOT_ALLOWED'),('POST',package+'/logout',auth,200,None),('GET',package+'/session',auth,401,'ACCOUNT_SESSION_INVALID'),('GET',hotel+'/session',auth,401,'ACCOUNT_SESSION_EXPIRED'),('POST',web+'/logout',wc,200,None),('POST',staff+'/logout',sc,200,None)]
                    for method,path,headers,status,error in checks:
                        actual,data,h=request(method,path,headers);assert actual==status,(method,path,actual,status,data);assert h['cache-control']=='no-store'
                        if error:assert data['error']==error,(path,data)
                        if status==200 and path in (package+'/session',hotel+'/session',web+'/session'):
                            assert data['account']['iumrahID']=='00123456';assert data['account']['displayName']==('Псевдоним' if path.startswith(package) else 'Тест Паломник')
                        if path in (web+'/logout',staff+'/logout') and status==200:assert 'Max-Age=0' in h['set-cookie']
                    print(f'{len(checks)} local identity HTTP cases passed')
                    body={'identifier':'00123456','password':V['password'],'device':{'installationID':INSTALL,'secret':DEVICE_SECRET,'name':'Fixture iPhone'}}
                    status,data,_=request('POST',package+'/login',body={**body,'password':'IncorrectPassword42'});assert status==401,(status,data)
                    status,data,_=request('POST',package+'/login',body=body);assert status==200,(status,data)
                    first=data['session']['token'];assert len(first)==43
                    status,data,_=request('POST',package+'/login',body={**body,'identifier':'fixture@example.invalid'});assert status==200,(status,data)
                    second=data['session']['token'];assert first!=second
                    assert request('GET',package+'/session',{'Authorization':'Bearer '+first})[0]==401
                    device={'Authorization':'Bearer '+second,'X-Iumrah-Device-Id':INSTALL,'X-Iumrah-Device-Secret':DEVICE_SECRET}
                    assert request('GET',package+'/security',{'Authorization':'Bearer '+second})[0]==428
                    assert request('GET',package+'/security',{**device,'X-Iumrah-Device-Secret':'x'*32})[0]==403
                    status,data,_=request('GET',package+'/security',device);assert status==200,(status,data);assert data['currentSessionID']=='fixture-binding';assert len(data['sessions'])==1
                    status,data,_=request('POST',package+'/security/claim-primary',device,{'password':V['password']});assert status==200 and data['currentDeviceIsPrimary'],(status,data)
                    status,data,_=request('POST',package+'/security/authorize/password',device,{'password':V['password']});assert status==200 and len(data['securityProof'])==43,(status,data)
                    status,data,_=request('POST',package+'/security/password/change',device,{'currentPassword':V['password'],'newPassword':'NewFixturePassword42'});assert status==200 and data['sessionsRevoked'],(status,data)
                    assert request('POST',package+'/password/recovery/start',body={'email':'fixture@example.invalid'})[0]==503
                    assert request('POST',package+'/password/recovery/confirm',body={'challengeID':'nonexistent','code':'123456','newPassword':'NewFixturePassword42'})[0]==400
                    status,data,_=request('DELETE',package+'/security/sessions/fixture-binding',device);assert status==200 and data['signedOut'] is True,(status,data)
                    assert request('GET',package+'/session',device)[0]==401
                    print('14 local login, device and credential cases passed')
                    status,data,_=request('GET','/api/package/flights/detail?number=HY335&date=2026-11-12&origin=TAS&destination=JED&time=09:30');assert status==200 and data['detail']==flight['details'][0]['expected'],(status,data)
                    status,data,_=request('GET','/api/package/flights/detail?number=HY335&date=2026-11-12&origin=TAS&destination=MED&time=09:30');assert status==200 and data=={'detail':None,'reason':'no_match'},(status,data)
                    status,data,_=request('GET','/api/package/flights/detail?number=bad');assert status==400,(status,data)
                    status,data,_=request('GET','/api/package/flights/recommendations?umrah_origin=TAS&from=2099-01-01&to=2099-01-02');assert status==200 and len(data['recommendations'])==1,(status,data);assert data['recommendations'][0]==flight['recommendations'][0]['expected']
                    status,data,_=request('GET','/api/package/flights/calendar?outbound_origin=TAS&outbound_destination=JED&adults=1&from=2099-01-01&to=2099-01-02');assert status==200 and data['ok'],(status,data)
                    status,data,_=request('GET','/api/package/storefront/flights?origin=TAS');assert status==200 and data['ok'],(status,data)
                    status,data,_=request('POST','/api/package/flights/recommendations/resolve',body={'completeID':'unknown','travelerCount':1,'origin':'TAS','outboundDestination':'JED','returnOrigin':'MED','returnDestination':'TAS'});assert status==404,(status,data)
                    print('7 local flight HTTP cases passed')
                    status,data,_=request('GET','/api/package/primary-hotel?city=Makkah&stars=5');assert status==200 and data['hotelId']=='fixture-hotel' and data['matchType']=='curatedPrimary',(status,data)
                    status,data,_=request('GET','/api/package/hotel/fixture-hotel/room-categories');assert status==200 and data['categories'][0]['id']=='fixture-hotel:DOUBLE',(status,data)
                    status,data,_=request('GET','/api/package/hotel/fixture-hotel/pricing-sources');assert status==200 and len(data['sources'])==1,(status,data)
                    assert request('GET','/api/package/hotel/missing/room-categories')[0]==404
                    assert request('POST','/api/package/smart/plan',body={'origin':'JED'})[0]==400
                    status,data,_=request('POST','/api/package/storefront/quote',body={'tier':'economy','travelers':2,'rooms':1,'hotelId':'fixture-hotel','hotelNights':7,'flight':{'outboundOrigin':'TAS','outboundDestination':'JED','outboundDate':'2099-01-02','inboundOrigin':'JED','inboundDestination':'TAS','inboundDate':'2099-01-09'},'price':1});assert status==200,(status,data)
                    assert data['quote']['totalPackagePrice']==3200,(status,data)
                    assert 'snapshot' not in data['quote'] and 'quoteProof' not in data['quote']
                    assert request('POST','/api/package/quote',body={})[0]==405
                    status,data,_=request('GET','/api/catalog/hotels?city=Makkah');assert status==200 and data['hotels'][0]['price']['nightlyUSD']==90,(status,data)
                    print('8 local hotel/package HTTP cases passed')
                except BaseException:
                    log.flush();print((tmp/'worker.log').read_text()[-12000:]);raise
                finally:
                    try:os.killpg(proc.pid,signal.SIGTERM)
                    except ProcessLookupError:pass
                    try:proc.wait(timeout=15)
                    except subprocess.TimeoutExpired:os.killpg(proc.pid,signal.SIGKILL);proc.wait()
        finally:config.unlink(missing_ok=True)
if __name__=='__main__':main()
