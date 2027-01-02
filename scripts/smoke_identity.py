#!/usr/bin/env python3
"""CI-only local workerd tests. No remote D1, no secrets or actual user data."""
import base64, hashlib, hmac, time
import json, sqlite3, subprocess, tempfile, urllib.request, urllib.parse
from pathlib import Path
from datetime import datetime, timezone
from local_runtime import local_env, open_local, free_port, local_worker
from test_identity_sql import ROOT, FIX, V, fixture_data, INSTALL, DEVICE_SECRET, PAST, FUTURE
BASE=None

def request(method,path,headers=None,body=None):
    h=dict(headers or {})
    if body is not None:h["Content-Type"]="application/json"
    req=urllib.request.Request(BASE+path,method=method,headers=h,data=json.dumps(body).encode() if body is not None else None)
    with open_local(req, timeout=5) as res: return res.status,json.loads(res.read()),res.headers

def build_seed(tmp, flight):
    with sqlite3.connect(':memory:') as db:
        fixture_data(db)
        db.execute('INSERT INTO iumrah_accounts(pilgrim_id,password_salt,password_hash,password_iterations,activated_at,password_updated_at) VALUES(?,?,?,?,?,?)',(123456,V['salt'],V['passwordDigest'],V['iterations'],PAST,PAST))
        db.execute('INSERT INTO iumrah_client_account_emails VALUES(?,?,?,?,?)',(123456,'fixture@example.invalid','fixture@example.invalid',PAST,PAST))
        db.execute('INSERT INTO iumrah_client_account_phones VALUES(?,?,?,?,?)',(123456,'+998901111111','+998901111111',PAST,PAST))
        db.execute('UPDATE pilgrims SET phone=? WHERE id=?',('+998901111111',123456))
        db.execute("INSERT INTO pilgrims(id,first_name,last_name) VALUES(777003,'Legacy','Fixture')")
        db.execute('INSERT INTO iumrah_accounts(pilgrim_id,password_salt,password_hash,password_iterations,activated_at,password_updated_at) VALUES(?,?,?,?,?,?)',(777003,V['salt'],V['passwordDigest'],V['iterations'],PAST,PAST))
        # Synthetic OTPs for contact-confirmation HTTP tests. No real email or SMS.
        salt='fixture-contact-salt';digest=base64.urlsafe_b64encode(hashlib.pbkdf2_hmac('sha256',b'012345',salt.encode(),100000)).decode().rstrip('=')
        for table,field,purpose,value,challenge in [('iumrah_client_email_challenges','email','verify_email','updated@example.invalid','fixture-email'),('iumrah_client_sms_challenges','phone','verify_phone','+998901234567','fixture-sms'),('iumrah_client_email_challenges','email','verify_email','fixture@example.invalid','challenge-login-fixture'),('iumrah_client_sms_challenges','phone','login_phone','+998901111111','sms-login-fixture')]:
            db.execute(f'INSERT INTO {table}(id,purpose,pilgrim_id,{field}_normalized,{field}_display,code_salt,code_hash,code_iterations,max_attempts,expires_at,created_at) VALUES(?,?,?,?,?,?,?,?,?,?,?)',(challenge,purpose,123456,value,value,salt,digest,100000,5,FUTURE,PAST))
        # Independent provisional profiles and an isolated booking for registration/activation tests.
        db.execute("INSERT INTO pilgrims(id,first_name,last_name,phone) VALUES(777001,'Phone','Fixture','+998901777001'),(777002,'Booking','Fixture','')")
        db.execute("INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id) VALUES('fixture-trip','fixture-booking',777002)")
        db.executescript((FIX/'booking-contact-proof-schema.sql').read_text())
        db.execute("INSERT INTO iumrah_guest_booking_email_challenges(id,email,salt,code_hash,created_at,expires_at,verified_at,verification_token_hash,proof_expires_at,consumed_at,booking_id) VALUES('fixture-booking-proof','booking@example.invalid','salt','hash',?,?,?,?,?,?,'fixture-booking')",(PAST,FUTURE,PAST,hashlib.sha256(b'a'*64).hexdigest(),FUTURE,PAST))
        db.execute("INSERT INTO iumrah_referral_codes VALUES(123456,?,?)",('IUMR-'+'A'*24,PAST))
        db.execute("INSERT INTO iumrah_client_email_challenges(id,purpose,pilgrim_id,email_normalized,email_display,code_salt,code_hash,expires_at,created_at) VALUES('challenge-register-fixture','verify_email',NULL,'registration@example.invalid','registration@example.invalid',?,?,?,?)",(salt,digest,FUTURE,PAST))
        db.execute("INSERT INTO iumrah_client_sms_challenges(id,purpose,pilgrim_id,phone_normalized,phone_display,code_salt,code_hash,expires_at,created_at) VALUES('sms-register-fixture','register_phone',777001,'+998901777001','+998901777001',?,?,?,?)",(salt,digest,FUTURE,PAST))
        db.execute("INSERT INTO iumrah_client_email_challenges(id,purpose,pilgrim_id,email_normalized,email_display,code_salt,code_hash,expires_at,created_at) VALUES('challenge-activate-fixture','verify_email',777002,'booking@example.invalid','booking@example.invalid',?,?,?,?)",(salt,digest,FUTURE,PAST))
        db.execute("INSERT INTO iumrah_client_sms_challenges(id,purpose,pilgrim_id,phone_normalized,phone_display,code_salt,code_hash,expires_at,created_at) VALUES('sms-booking-fixture','verify_phone',777002,'+998901777002','+998901777002',?,?,?,?)",(salt,digest,FUTURE,PAST))
        scope=hashlib.sha256((V['sessionHash']+':fixture-binding').encode()).hexdigest()[:24]
        db.execute("INSERT INTO iumrah_client_email_challenges(id,purpose,pilgrim_id,email_normalized,email_display,code_salt,code_hash,expires_at,created_at) VALUES(?,'verify_email',123456,'fixture@example.invalid','fixture@example.invalid',?,?,?,?)",('challenge-recovery-'+scope+'-fixture',salt,digest,FUTURE,PAST))
        db.executescript((FIX/'flight-schema.sql').read_text())
        row=flight['recommendations'][0]['row']
        db.execute('INSERT INTO curated_flight_offers(id,source_candidate_id,outbound_origin,outbound_destination,outbound_date,airline_codes_json,airline_names_json,flight_numbers_json,itinerary_json,total_fare,per_traveler_fare,currency,traveler_count,observed_at,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)',(row['id'],'synthetic','TAS','JED',row['outbound_date'],row['airline_codes_json'],row['airline_names_json'],row['flight_numbers_json'],row['itinerary_json'],111,111,'USD',1,row['observed_at'],PAST,PAST))
        # Seed both providers and a legacy search cache entry for the new HTTP routes.
        for provider in ('apple','google'):
            db.executemany(f'INSERT INTO iumrah_client_{provider}_links VALUES(?,?,?,?)',[(provider+'-one',123456,PAST,PAST),(provider+'-two',654321,PAST,PAST)])
        identity='{"legs":[{"origin":"TAS","destination":"JED","departure_date":"2099-01-02"}],"adults":2,"children":0,"infants_in_seat":0,"infants_on_lap":0,"cabin_class":"economy","allow_self_transfer":true,"market":"US"}'
        payload=json.dumps({'ok':True,'source':'ignav','itineraries':[{'legs':[{'origin':'TAS','departure_at':'2020-01-01T00:00:00Z'}]},{'legs':[{'origin':'TAS','departure_at':'2099-01-02T12:00:00Z'}]}]})
        db.execute('INSERT INTO flight_search_cache VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)',(hashlib.sha256(identity.encode()).hexdigest(),identity,payload,'TAS','JED','2099-01-02',None,None,None,'a2-c0-s0-l0','economy',PAST,PAST,'2099-01-01T00:00:00.000Z','2099-01-02'))
        # D1 enforces foreign keys; create and populate parents first.
        order=['pilgrims','iumrah_accounts','iumrah_client_account_emails','iumrah_client_account_phones','iumrah_account_sessions','iumrah_client_devices','iumrah_client_session_bindings','curated_flight_offers','iumrah_client_apple_links','iumrah_client_google_links','flight_search_cache','iumrah_client_email_challenges','iumrah_client_sms_challenges','pilgrim_trips','iumrah_referral_codes','iumrah_guest_booking_email_challenges']
        inserts=[]
        for table in order:
            columns=[row[1] for row in db.execute(f'PRAGMA table_info({table})')]
            quoted=','.join('quote("'+c+'")' for c in columns)
            for row in db.execute(f'SELECT {quoted} FROM {table}'):
                inserts.append(f'INSERT INTO {table} ('+','.join(columns)+') VALUES ('+','.join(row)+');')
        (tmp/'hotels.sql').write_text((FIX/'hotels-schema.sql').read_text()+'\n'+(FIX/'flight-schema.sql').read_text()+'\n'+(FIX/'hotel-catalog-schema.sql').read_text()+'\n'+(FIX/'booking-contact-proof-schema.sql').read_text()+'\n'+(FIX/'hotel-account-erasure-schema.sql').read_text()+'\n'+'\n'.join(inserts)+'\n'+"INSERT INTO hotels(id,slug,name,city,stars,status) VALUES('fixture-hotel','fixture-hotel','Fixture Hotel','Mecca',5,'published');\nINSERT INTO hotel_price_cache(hotel_id,nightly_price_usd,provider,status) VALUES('fixture-hotel',100,'expedia','stale');\nINSERT INTO hotel_price_overrides(hotel_id,nightly_price_usd) VALUES('fixture-hotel',90);\nINSERT INTO primary_hotels(city,star_category,position,hotel_id) VALUES('Mecca',5,1,'fixture-hotel');\nINSERT INTO hotel_room_categories(id,hotel_id,category,display_name,max_guests,bed_configuration,position) VALUES('fixture-hotel:DOUBLE','fixture-hotel','DOUBLE','Double Room',2,'1 King Bed',1);\nINSERT INTO hotel_sources(id,hotel_id,provider,source_url) VALUES('fixture-src','fixture-hotel','booking','https://example.invalid/hotel');\nINSERT INTO flight_calendar_fares VALUES('fixture-out','TAS','JED',NULL,NULL,'a2-c0-s0-l0','economy','2099-01-02',NULL,400,200,'USD','2099-01-01','2099-01-01','2099-01-10');\nINSERT INTO flight_calendar_fares VALUES('fixture-back','JED','TAS',NULL,NULL,'a2-c0-s0-l0','economy','2099-01-09',NULL,400,200,'USD','2099-01-01','2099-01-01','2099-01-10');\n")
    with sqlite3.connect(':memory:') as db:
        db.executescript((FIX/'bookings-schema.sql').read_text())
        db.execute('INSERT INTO staff_recovery_state(id,credential_version,password_salt,password_hash) VALUES(1,2,?,?)',(V['salt'],V['staffPasswordDigest']))
        challenge='a'*48
        digest=hmac.new(V['fixtureSecret'].encode(),f'staff-recovery-v1:owner@example.invalid:{challenge}:012345'.encode(),hashlib.sha256).hexdigest()
        db.execute('UPDATE staff_recovery_state SET challenge_id=?,code_hash=?,expires_at=? WHERE id=1',(challenge,digest,int(time.time()*1000)+600000))
        primary=hashlib.sha256(b'fixture-booking-primary-token-123456').hexdigest()
        alternate=hashlib.sha256(b'fixture-booking-device-token-123456').hexdigest()
        db.execute("INSERT INTO bookings(id,access_token_hash,status,created_at,updated_at,lang,plan_id,total_cents,per_pilgrim_cents,traveler_count,rooms,origin_code,outbound_destination,return_origin,start_date,end_date,payload_json) VALUES('fixture-booking',?,'PAID',?,?,'en','fixture',100,100,1,1,'TAS','JED','JED','2099-01-01','2099-01-05',?)",(primary,PAST,PAST,json.dumps({'pilgrimProfile':{'email':'booking@example.invalid','emailVerifiedAt':PAST}})))
        db.execute("INSERT INTO booking_device_grants_v3 VALUES('fixture-booking',?,?,'email','booking@example.invalid',?,NULL)",(alternate,primary,PAST))
        output=[]
        for table in ['staff_recovery_state','bookings','booking_device_grants_v3']:
            columns=[row[1] for row in db.execute(f'PRAGMA table_info({table})')];quoted=','.join('quote("'+c+'")' for c in columns)
            for row in db.execute(f'SELECT {quoted} FROM {table}'):
                output.append(f'INSERT INTO {table} ('+','.join(columns)+') VALUES ('+','.join(row)+');')
        (tmp/'bookings.sql').write_text((FIX/'bookings-schema.sql').read_text()+'\n'+'\n'.join(output)+'\n')

    # Public share fixtures are independent of account registration fixtures.
    with (tmp/'hotels.sql').open('a') as f:
        f.write((FIX/'booking-share-operations-schema.sql').read_text())
        f.write((FIX/'booking-identity-schema.sql').read_text())
        f.write("\nINSERT INTO pilgrim_trips(id,booking_id,pilgrim_id,status) VALUES('share-fixture','IUM-2026-AB23456',654321,'ready_to_travel');\nINSERT INTO booking_travelers(id,booking_id,position) VALUES('share-person','IUM-2026-AB23456',1);\nINSERT INTO booking_travel_documents(id,booking_id,document_kind,title,object_key,content_type) VALUES('share-visa','IUM-2026-AB23456','visa','Private visa','private-object','application/pdf');\nINSERT INTO booking_document_publication_v3 VALUES('share-visa','IUM-2026-AB23456','published','[\"visa:1\"]');\n")
    with (tmp/'bookings.sql').open('a') as f:
        f.write((FIX/'booking-share-schema.sql').read_text())
        digest=hashlib.sha256(b'fixture-share-owner-token-123456').hexdigest()
        f.write("\nINSERT INTO bookings(id,access_token_hash,status,created_at,updated_at,lang,plan_id,total_cents,per_pilgrim_cents,traveler_count,rooms,origin_code,outbound_destination,return_origin,start_date,end_date,payload_json) VALUES('IUM-2026-AB23456','"+digest+"','paid','2099-01-01','2099-01-01','en','fixture',100,100,1,1,'TAS','MED','JED','2099-01-01','2099-01-05','{\"visaType\":\"umrah\",\"passport\":\"PRIVATE-FIXTURE\",\"hotelNames\":{\"makkah\":\"Fixture Hotel\"}}');\n")

    # FlightHub has its own D1; never put this schema in HOTELS_DB.
    hub_seed="""
INSERT INTO flights(id,flight_key,airline_code,flight_number,origin,destination,departure_date,departure_at,arrival_at,created_at,updated_at) VALUES('fixture-hub','HY|HY335|TAS|JED|'||date('now','+5 hours','+1 day'),'HY','HY335','TAS','JED',date('now','+5 hours','+1 day'),date('now','+5 hours','+1 day')||'T01:00:00Z',date('now','+5 hours','+1 day')||'T06:00:00Z',datetime('now'),datetime('now'));
INSERT INTO flight_offers(id,flight_id,provider,amount_minor,currency,price_scope,checked_at,created_at,updated_at) VALUES('fixture-hub-offer','fixture-hub','ignav',10000,'USD','api_observed_not_bookable',strftime('%Y-%m-%dT%H:%M:%fZ','now'),datetime('now'),datetime('now'));
INSERT INTO flight_discovery_cache(source,discovery_key,origin,destination,departure_date,observed_at,expires_at,raw_price_minor,currency) VALUES('aviasales_data','fixture-hub-hint','TAS','JED',date('now','+5 hours','+1 day'),datetime('now'),datetime('now','+1 day'),12345,'USD');
"""
    (tmp/'flights.sql').write_text((FIX/'flight-hub-schema.sql').read_text()+hub_seed)

def main():
    global BASE
    with tempfile.TemporaryDirectory(prefix='kepler-identity-') as tmp:
        tmp=Path(tmp)
        env=local_env(tmp)
        config=ROOT/'.kepler-fixture.generated.json'
        p=json.loads((ROOT/'wrangler.json').read_text());p.pop('build');p['name']='kepler-local-identity-fixtures'
        flight=json.loads((FIX/'flight-parity.json').read_text())
        p['vars']={'IUMRAH_SUPERADMIN_LOGIN':'fixture-owner','IUMRAH_SUPERADMIN_PASSWORD':'fixture-initial-password','PACKAGE_QUOTE_SEAL_KEY':'fixture-key','KEPLER_IDENTITY_FIXTURE_MODE':'local-fixtures-v1','IUMRAH_SESSION_SECRET':V['fixtureSecret'],'KEPLER_FLIGHT_FIXTURE_MODE':'local-fixtures-v1','KEPLER_FLIGHT_FIXTURE_PAYLOAD':json.dumps(flight['details'][0]['payload']),'KEPLER_FLIGHT_FIXTURE_NOW':str(flight['details'][0]['now']),'KEPLER_HOTEL_FIXTURE_MODE':'local-fixtures-v1'}
        p['vars']['IUMRAH_ADMIN_RECOVERY_EMAIL']='owner@example.invalid'
        p['vars']['GOOGLE_SERVER_CLIENT_ID']='fixture-client.apps.googleusercontent.com'
        oauth=json.loads(subprocess.check_output(['node',str(ROOT/'scripts/generate_oauth_smoke.mjs')],cwd=ROOT,timeout=10))
        p['vars']['KEPLER_OAUTH_FIXTURE_MODE']='local-fixtures-v1'
        p['vars']['KEPLER_OAUTH_FIXTURE_JWKS']=json.dumps(oauth['jwks'])
        p['vars']['RESEND_API_KEY']='fixture-only-no-delivery'
        avia=next(c for c in json.loads((FIX/'aviasales-parity.json').read_text()) if c['name'].startswith('sparse calendar preserves'))
        p['vars']['KEPLER_AVIASALES_FIXTURE_PAYLOAD']=json.dumps([{'url':url,'body':body} for url,body in zip(avia['expected']['urls'],avia['payloads'])])
        ignav=json.loads((FIX/'ignav-parity.json').read_text())[0]
        p['vars']['KEPLER_IGNAV_FIXTURE_PAYLOAD']=json.dumps({'request':ignav['normalized'],'response':ignav['upstream']})
        p['d1_databases']=[{'binding':'HOTELS_DB','database_name':'kepler-fixture-hotels','database_id':'00000000-0000-4000-8000-000000000001'},{'binding':'BOOKINGS_DB','database_name':'kepler-fixture-bookings','database_id':'00000000-0000-4000-8000-000000000002'},{'binding':'FLIGHTS_DB','database_name':'kepler-fixture-flights','database_id':'00000000-0000-4000-8000-000000000003'}]
        assert not config.exists();config.write_text(json.dumps(p))
        try:
            build_seed(tmp, flight)
            for name in ['hotels','bookings','flights']:
                subprocess.run(['wrangler','d1','execute','kepler-fixture-'+name,'--local','--persist-to',str(tmp/'state'),'--config',str(config),'--file',str(tmp/(name+'.sql'))],cwd=ROOT,env=env,check=True,timeout=90)
            port=free_port()
            with local_worker(ROOT, config, tmp/'state', env, port, tmp/'worker.log') as base:
                BASE=base
                package='/api/package/client/account';hotel='/api/catalog/hotels/client/account';web='/api/account';staff='/api/auth/staff'
                auth={'Authorization':'Bearer '+V['sessionToken']};wc={'Cookie':'iumrah_account_session='+V['sessionToken']};sc={'Cookie':'iumrah_staff_session='+V['staffToken']}
                # Legacy HotelsWorker contracts: independent synthetic account.
                assert request('POST',hotel+'/login',body={'iumrahID':'00777003','password':'IncorrectPassword42'})[0]==401
                code,legacy,_=request('POST',hotel+'/login',body={'iumrahID':'00777003','password':V['password']});assert code==200 and legacy['account']['iumrahID']=='00777003',(code,legacy)
                legacy_auth={'Authorization':'Bearer '+legacy['session']['token']}
                assert request('PUT',hotel+'/profile',body={'firstName':'A','lastName':'B'})[0]==401
                assert request('PUT',hotel+'/profile',legacy_auth,{'firstName':'__typename','lastName':'Fixture'})[1]['error']=='PROFILE_NAME_REQUIRED'
                code,profile,_=request('PUT',hotel+'/profile',legacy_auth,{'firstName':'  Updated   Name  ','lastName':'Fixture','email':'legacy@example.invalid'});assert code==200 and profile['account']['displayName']=='Updated Name Fixture',(code,profile)
                assert request('GET',hotel+'/session',legacy_auth)[1]['account']['email']=='legacy@example.invalid'
                assert request('POST',hotel+'/logout',legacy_auth)[0]==200
                assert request('PUT',hotel+'/profile',legacy_auth,{'firstName':'A','lastName':'B'})[0]==401
                assert request('DELETE',hotel+'/profile',legacy_auth)[0]==401
                code,legacy,_=request('POST',hotel+'/login',body={'iumrahID':'00777003','password':V['password']});assert code==200
                legacy_auth={'Authorization':'Bearer '+legacy['session']['token']}
                assert request('DELETE',hotel+'/profile',legacy_auth)[0]==200
                assert request('GET',hotel+'/session',legacy_auth)[0]==401
                assert request('POST',hotel+'/login',body={'iumrahID':'00777003','password':V['password']})[0]==401
                status,hub,_=request('GET','/v1/public/flights?origin=TAS');assert status==200 and hub['total']==1 and hub['flights'][0]['offers'][0]['fresh'] is True,(status,hub)
                key=hub['flights'][0]['flight_key'];assert request('GET','/v1/public/price-history?flight_key='+urllib.parse.quote(key))[1]['flight']['flight_key']==key
                status,hub,_=request('GET','/api/flight-hub/v1/public/itineraries?origin=TAS');assert status==200 and hub['total']==1 and hub['itineraries'][0]['detail_status']=='complete' and hub['discoveries'][0]['price_status']=='cached_not_confirmed',(status,hub)
                assert request('GET','/v1/public/itineraries/direct%3Afixture-hub')[1]['itinerary']['id']=='direct:fixture-hub'
                assert request('GET','/v1/public/status')[1]['counts']['flights']==1
                assert request('GET','/v1/public/flights?airline=bad')[0]==400
                # Public share authorization, document projection and revocation.
                share='/api/package/booking/IUM-2026-AB23456/share'
                assert request('POST',share)[0]==404
                assert request('POST',share,auth)[0]==404 # different pilgrim
                owner={'X-Booking-Token':'fixture-share-owner-token-123456'}
                code,made,_=request('POST',share,owner);assert code==201 and made['permissions']=='viewer',(code,made)
                read='/api/package/shares/'+made['shareURL'].split('/')[-1]
                assert request('POST',read)[0]==405
                code,data,headers=request('GET',read);assert code==200 and headers['referrer-policy']=='no-referrer'
                trip=data['trip'];assert trip['status']=='ready_to_travel' and trip['documents']['visa']=={'status':'ready','type':'umrah','generalRulesOnly':True}
                assert trip['documents']['flightTickets']['status']=='not_confirmed' and not trip['permissions']['canPay']
                assert 'PRIVATE-FIXTURE' not in json.dumps(data) and 'private-object' not in json.dumps(data)
                assert request('DELETE',share,auth)[0]==404
                assert request('DELETE',share,owner)[0]==200
                assert request('GET',read)[0]==404
                # Valid, genuinely signed ephemeral RS256 JWTs exercise the complete
                # provider flow without network calls or authenticating real users.
                oauth_device={'installationID':'oauth-fixture-device-123','secret':'o'*32,'name':'OAuth Fixture'}
                def oauth_body(name):return {'identityToken':oauth['tokens'][name],'nonce':oauth['nonce'],'device':oauth_device}
                for provider,case in [('apple','forged'),('google','wrongAudience'),('google','wrongNonce')]:
                    assert request('POST',package+'/'+provider+'/sign-in',body=oauth_body(case))[1]['error']==provider.upper()+'_TOKEN_INVALID'
                status,created,_=request('POST',package+'/apple/sign-in',body=oauth_body('apple'));assert status==200 and created['account']['email']=='oauth-fixture@example.invalid',(status,created)
                oauth_id=created['account']['iumrahID'];oauth_token=created['session']['token']
                assert request('POST',package+'/apple/sign-in',body=oauth_body('apple'))[1]['error']=='APPLE_TOKEN_REPLAYED'
                status,existing,_=request('POST',package+'/apple/sign-in',body=oauth_body('appleNoEmail'));assert status==200 and existing['account']['iumrahID']==oauth_id,(status,existing)
                assert request('GET',package+'/session',{'Authorization':'Bearer '+oauth_token})[0]==401
                oauth_auth={'Authorization':'Bearer '+existing['session']['token'],'X-Iumrah-Device-Id':oauth_device['installationID'],'X-Iumrah-Device-Secret':oauth_device['secret']}
                status,linked,_=request('POST',package+'/google/link',oauth_auth,oauth_body('googleLink'));assert status==200 and linked['googleLinked'] and linked['iumrahID']==oauth_id,(status,linked)
                status,reauth,_=request('POST',package+'/security/authorize/google',oauth_auth,oauth_body('googleReauth'));assert status==200 and reauth['securityProof'] and reauth['overview']['currentDeviceIsPrimary'],(status,reauth)
                status,web_oauth,headers=request('POST',web+'/google/sign-in',body=oauth_body('googleSignIn'));assert status==200 and web_oauth['account']['iumrahID']==oauth_id and 'session' not in web_oauth,(status,web_oauth)
                assert request('GET',web+'/session',{'Cookie':headers['set-cookie'].split(';',1)[0]})[0]==200
                # Malformed JWTs and unauthenticated paths must fail before any provider request.
                for provider in ('apple','google'):
                    assert request('POST',package+'/'+provider+'/sign-in',body={'identityToken':'not-a-jwt','nonce':'a'*32})[1]['error']==provider.upper()+'_TOKEN_INVALID'
                    assert request('GET',package+'/'+provider+'/sign-in')[0]==405
                    assert request('POST',package+'/'+provider+'/link',body={})[0]==401
                    assert request('POST',package+'/security/authorize/'+provider,body={})[0]==401
                    assert request('POST',web+'/'+provider+'/sign-in',body={})[1]['error']=='INVALID_REQUEST'
                assert request('POST',web+'/login',body={})[1]['error']=='MISSING_CREDENTIALS'
                assert request('POST',web+'/register/start',body={'email':'invalid'})[1]['error']=='EMAIL_INVALID'
                assert request('POST',web+'/recovery/confirm',body={})[1]['error']=='INVALID_REQUEST'
                assert request('GET',web+'/public-card')[0]==401
                assert request('GET',web+'/public-card',wc)[0]==200
                assert request('GET',web+'/public/00123456')[0]==401
                assert request('POST',web+'/login',{'Origin':'https://cross-site.invalid'},{})[0]==403
                # Registration and staff login HTTP tests run in the existing isolated CI job.
                regdevice={'installationID':'registration-fixture-device-123','secret':'r'*32,'name':'Registration iPhone'}
                assert request('POST',staff+'/login',body={'login':'fixture-owner','password':'wrong'})[0]==401
                status,data,headers=request('POST',staff+'/login',body={'login':'fixture-owner','password':V['staffPassword']});assert status==200 and data['role']=='superadmin',(status,data)
                staff_cookie=headers['set-cookie'].split(';',1)[0];assert request('GET',staff+'/session',{'Cookie':staff_cookie})[0]==200
                assert request('POST',staff+'/login',{'Origin':'https://cross-site.invalid'},{'login':'fixture-owner','password':V['staffPassword']})[0]==403
                recovery_headers={**auth,'X-Iumrah-Device-Id':INSTALL,'X-Iumrah-Device-Secret':DEVICE_SECRET}
                scope=hashlib.sha256((V['sessionHash']+':fixture-binding').encode()).hexdigest()[:24]
                rec={'method':'email','challengeID':'challenge-recovery-'+scope+'-fixture','code':'012345'}
                assert request('POST',package+'/security/recovery/confirm',recovery_headers,{**rec,'challengeID':'fixture-email'})[1]['error']=='VERIFICATION_CODE_INVALID'
                status,data,_=request('POST',package+'/security/recovery/confirm',recovery_headers,rec);assert status==200 and data['securityProof'] and data['overview']['currentDeviceIsPrimary'],(status,data)
                assert request('POST',package+'/security/recovery/confirm',recovery_headers,rec)[0]==400
                assert request('POST',package+'/register/email/start',body={'email':'fresh@example.invalid'})[1]['error']=='EMAIL_DELIVERY_NOT_CONFIGURED'
                for channel,cid,expected in [('email','challenge-register-fixture','registration@example.invalid'),('sms','sms-register-fixture','+998901777001')]:
                    path=package+'/register/'+channel+'/confirm';data={'challengeID':cid,'code':'012345','firstName':'Registration','lastName':'Fixture','device':regdevice,'password':'FixturePassword42'}
                    assert request('POST',path,body={**data,'code':'000000'})[0]==400
                    status,out,_=request('POST',path,{'X-Iumrah-Referral-Code':'IUMR-'+'A'*24},data);assert status==200 and out['account']['email' if channel=='email' else 'phone']==expected,(status,out)
                    assert request('GET',package+'/session',{'Authorization':'Bearer '+out['session']['token']})[0]==200
                    assert request('POST',path,body=data)[0] in (400,409)
                booking_headers={'X-Booking-Token':'fixture-booking-primary-token-123456'}
                phone_path=package+'/phone/status?bookingID=fixture-booking'
                assert request('GET',phone_path)[0]==401
                assert request('GET',phone_path,booking_headers)[1]['verified'] is False
                phone_body={'bookingID':'fixture-booking','challengeID':'sms-booking-fixture','code':'012345'}
                assert request('POST',package+'/phone/start',booking_headers,{'bookingID':'fixture-booking','phone':'+998901777002'})[1]['error']=='SMS_DELIVERY_NOT_CONFIGURED'
                assert request('POST',package+'/phone/confirm',booking_headers,{**phone_body,'code':'000000'})[0]==400
                status,verified,_=request('POST',package+'/phone/confirm',booking_headers,phone_body);assert status==200 and verified['phone']=='+998901777002',(status,verified)
                assert request('GET',phone_path,booking_headers)[1]['verified'] is True
                assert request('POST',package+'/phone/confirm',booking_headers,phone_body)[0]==400
                activation={'bookingID':'fixture-booking','challengeID':'challenge-activate-fixture','code':'012345','device':regdevice,'password':'FixturePassword42'}
                assert request('POST',package+'/activate/email/confirm',body=activation)[0]==401
                assert request('POST',package+'/activate/email/confirm',{'X-Booking-Token':'invalid-booking-token-1234567890'},activation)[0]==403
                status,out,_=request('POST',package+'/activate/email/confirm',{'X-Booking-Token':'fixture-booking-device-token-123456'},activation);assert status==200 and out['account']['iumrahID']=='00777002',(status,out)
                assert request('POST',package+'/activate/email/confirm',{'X-Booking-Token':'fixture-booking-primary-token-123456'},activation)[0]==409
                booking_session={'bookingID':'fixture-booking','verificationToken':'a'*64,'channel':'email','device':regdevice}
                assert request('POST',package+'/booking-session',booking_headers,{**booking_session,'verificationToken':'b'*64})[0]==403
                status,linked,_=request('POST',package+'/booking-session',booking_headers,booking_session);assert status==200 and linked['account']['iumrahID']=='00777002',(status,linked)
                assert request('GET',package+'/session',{'Authorization':'Bearer '+linked['session']['token']})[0]==200
                checks=[('GET',package+'/session',{},401,'ACCOUNT_SESSION_REQUIRED'),('GET',hotel+'/session',{},401,'ACCOUNT_AUTH_REQUIRED'),('GET',package+'/session',{'Authorization':'Bearer unknown'},401,'ACCOUNT_SESSION_INVALID'),('GET',hotel+'/session',{'Authorization':'Bearer unknown'},401,'ACCOUNT_SESSION_EXPIRED'),('GET',package+'/session',auth,200,None),('GET',hotel+'/session',auth,200,None),('GET',web+'/session',wc,200,None),('GET',staff+'/session',sc,200,None),('GET',staff+'/session',{'Cookie':'iumrah_staff_session=forged'},401,None),('POST',web+'/logout',{**wc,'Origin':'https://cross-site.invalid'},403,'ORIGIN_NOT_ALLOWED'),('POST',staff+'/logout',{'Origin':'https://cross-site.invalid'},403,'ORIGIN_NOT_ALLOWED'),('GET',package+'/logout',auth,405,'METHOD_NOT_ALLOWED'),('POST',package+'/apple/sign-in',{},401,'APPLE_TOKEN_INVALID'),('POST',package+'/logout',auth,200,None),('GET',package+'/session',auth,401,'ACCOUNT_SESSION_INVALID'),('GET',hotel+'/session',auth,401,'ACCOUNT_SESSION_EXPIRED'),('POST',web+'/logout',wc,200,None),('POST',staff+'/logout',sc,200,None)]
                for method,path,headers,status,error in checks:
                    actual,data,h=request(method,path,headers);assert actual==status,(method,path,actual,status,data);assert h['cache-control']=='no-store'
                    if error:assert data['error']==error,(path,data)
                    if status==200 and path in (package+'/session',hotel+'/session',web+'/session'):
                        assert data['account']['iumrahID']=='00123456';assert data['account']['displayName']==('Псевдоним' if path.startswith(package) else 'Тест Паломник')
                    if path in (web+'/logout',staff+'/logout') and status==200:assert 'Max-Age=0' in h['set-cookie']
                print(f'{len(checks)} local identity HTTP cases passed')
                recovery={'email':'owner@example.invalid','challengeID':'a'*48,'code':'012345','password':'NewStaffFixturePassword42'}
                assert request('POST',staff+'/recovery/start',body={'email':'other@example.invalid'})[1]['error']=='STAFF_RECOVERY_INVALID_CONTACT'
                assert request('POST',staff+'/recovery/start',body={'email':'owner@example.invalid'})[0]==503 # no preview delivery
                assert request('POST',staff+'/recovery/confirm',body={**recovery,'code':'999999'})[0]==400
                assert request('POST',staff+'/recovery/confirm',body=recovery)[0]==200
                assert request('POST',staff+'/recovery/confirm',body=recovery)[0]==400
                assert request('GET',staff+'/session',sc)[0]==401
                assert request('POST',staff+'/login',body={'login':'fixture-owner','password':V['staffPassword']})[0]==401
                assert request('POST',staff+'/login',body={'login':'fixture-owner','password':recovery['password']})[0]==200
                public=package.replace('/client/account','/public/id/00123456')
                assert request('GET',public)[0]==403
                status,data,h=request('GET',public+'?v=0K5niIGLiGdgnXdKljelDpnanMtqCjO3LB1o8SwVvmU');assert status==200 and data['identity']['displayName']=='Псевдоним' and h['referrer-policy']=='no-referrer',(status,data)
                assert request('GET',public.replace('00123456','00654321')+'?v=0K5niIGLiGdgnXdKljelDpnanMtqCjO3LB1o8SwVvmU')[0]==403
                assert request('POST',public)[0]==405

                body={'identifier':'00123456','password':V['password'],'device':{'installationID':INSTALL,'secret':DEVICE_SECRET,'name':'Fixture iPhone'}}
                status,data,_=request('POST',package+'/login',body={**body,'password':'IncorrectPassword42'});assert status==401,(status,data)
                status,web_login,headers=request('POST',web+'/login',body=body);assert status==200 and 'session' not in web_login,(status,web_login)
                web_cookie=headers['set-cookie'].split(';',1)[0];assert request('GET',web+'/session',{'Cookie':web_cookie})[0]==200
                assert 'HttpOnly' in headers['set-cookie'] and 'Secure' in headers['set-cookie']
                status,data,_=request('POST',package+'/login',body=body);assert status==200,(status,data)
                first=data['session']['token'];assert len(first)==43
                status,data,_=request('POST',package+'/login',body={**body,'identifier':'fixture@example.invalid'});assert status==200,(status,data)
                second=data['session']['token'];assert first!=second
                assert request('GET',package+'/session',{'Authorization':'Bearer '+first})[0]==401
                # Passwordless email/SMS share the same session binding and rotate its token.
                for suffix,payload,error in [('email',{'email':'fixture@example.invalid'},'EMAIL_DELIVERY_NOT_CONFIGURED'),('sms',{'phone':'+998901111111'},'SMS_DELIVERY_NOT_CONFIGURED')]:
                    status,data,_=request('POST',package+'/login/'+suffix+'/start',body=payload);assert status==503 and data['error']==error,(status,data)
                assert request('POST',package+'/login/email/start',body={'email':'bad'})[1]['error']=='EMAIL_INVALID'
                assert request('POST',package+'/login/email/start',body={'email':'missing@example.invalid'})[1]['error']=='EMAIL_ACCOUNT_NOT_FOUND'
                assert request('POST',package+'/login/sms/start',body={'phone':'+12025550123'})[1]['error']=='SMS_COUNTRY_UNSUPPORTED'
                assert request('GET',package+'/login/email/confirm')[0]==405
                otp_device=body['device']
                for suffix,challenge in [('email','challenge-login-fixture'),('sms','sms-login-fixture')]:
                    path=package+'/login/'+suffix+'/confirm'
                    otp={'challengeID':challenge,'code':'012345','device':otp_device}
                    assert request('POST',path,body={**otp,'code':'999999'})[1]['error']=='VERIFICATION_CODE_INVALID'
                    assert request('POST',path,body={**otp,'device':{**otp_device,'secret':'x'*32}})[1]['error']=='DEVICE_ID_CONFLICT'
                    status,data,_=request('POST',path,body=otp);assert status==200 and data['account']['iumrahID']=='00123456',(status,data)
                    assert request('GET',package+'/session',{'Authorization':'Bearer '+second})[0]==401
                    second=data['session']['token'];assert len(second)==43
                    assert request('POST',path,body=otp)[1]['error']=='VERIFICATION_CODE_INVALID'
                assert request('POST',package+'/login/email/confirm',body={'challengeID':'fixture-email','code':'012345','device':otp_device})[1]['error']=='VERIFICATION_CODE_INVALID'
                device={'Authorization':'Bearer '+second,'X-Iumrah-Device-Id':INSTALL,'X-Iumrah-Device-Secret':DEVICE_SECRET}
                assert request('GET',package+'/security',{'Authorization':'Bearer '+second})[0]==428
                assert request('GET',package+'/security',{**device,'X-Iumrah-Device-Secret':'x'*32})[0]==403
                status,data,_=request('GET',package+'/security',device);assert status==200,(status,data);assert data['currentSessionID']=='fixture-binding';assert len(data['sessions'])==1
                registration={'device':{'installationID':INSTALL,'secret':DEVICE_SECRET,'name':'Registered Fixture iPhone'}}
                status,data,_=request('POST',package+'/security/register',{'Authorization':'Bearer '+second},registration);assert status==200 and data['currentSessionID']=='fixture-binding' and data['sessions'][0]['deviceName']=='Registered Fixture iPhone',(status,data)
                assert request('POST',package+'/security/register',{'Authorization':'Bearer '+second},{'device':{**registration['device'],'secret':'x'*32}})[0]==403
                assert request('POST',package+'/security/register',{'Authorization':'Bearer '+second},{'device':{**registration['device'],'installationID':'another-installation-123'}})[0]==409
                assert request('POST',package+'/security/register',{},registration)[0]==401
                status,data,_=request('POST',package+'/security/claim-primary',device,{'password':V['password']});assert status==200 and data['currentDeviceIsPrimary'],(status,data)
                status,data,_=request('GET',package+'/public-card',device);assert status==200 and data['url']=='https://iumrah.app/id/00123456?v=0K5niIGLiGdgnXdKljelDpnanMtqCjO3LB1o8SwVvmU',(status,data)
                assert request('GET',package+'/public-card')[0]==401
                assert request('POST',package+'/apple/unlink',{**device,'X-Iumrah-Device-Secret':'x'*32})[0]==403
                for provider in ('apple','google'):
                    assert request('POST',package+'/'+provider+'/unlink',device)[0]==200
                status,data,_=request('GET',package+'/security',device);assert status==200 and not data['apple']['linked'] and not data['google']['linked'],(status,data)
                status,data,_=request('POST',package+'/security/authorize/password',device,{'password':V['password']});assert status==200 and len(data['securityProof'])==43,(status,data)
                for path,challenge,field,value in [('/email','fixture-email','email','updated@example.invalid'),('/security/phone','fixture-sms','phone','+998901234567')]:
                    status,data,_=request('POST',package+'/security/authorize/password',device,{'password':V['password']});assert status==200,(status,data)
                    verified={**device,'X-Iumrah-Security-Proof':data['securityProof']}
                    assert request('GET',package+path+'/confirm',device)[0]==405
                    assert request('POST',package+path+'/confirm',device,{'challengeID':challenge,'code':'012345'})[1]['error']=='SECURITY_REAUTH_REQUIRED'
                    assert request('POST',package+path+'/start',verified,{field:value})[0]==503  # preview must not deliver
                    assert request('POST',package+path+'/confirm',verified,{'challengeID':challenge,'code':'999999'})[1]['error']=='VERIFICATION_CODE_INVALID'
                    status,data,_=request('POST',package+path+'/confirm',verified,{'challengeID':challenge,'code':'012345'});assert status==200 and data[field]==value and data['verifiedAt'],(status,data)
                    assert request('POST',package+path+'/confirm',verified,{'challengeID':challenge,'code':'012345'})[1]['error']=='SECURITY_REAUTH_REQUIRED'
                status,data,_=request('GET',package+'/security',device);assert status==200 and data['loginEmail']['email']=='updated@example.invalid' and data['loginPhone']['phone']=='+998901234567',(status,data)
                status,data,_=request('GET',package+'/session',device);assert status==200 and data['account']['email']=='updated@example.invalid' and data['account']['phone']=='+998901234567',(status,data)
                status,data,_=request('POST',package+'/security/password/change',device,{'currentPassword':V['password'],'newPassword':'NewFixturePassword42'});assert status==200 and data['sessionsRevoked'],(status,data)
                assert request('POST',package+'/password/recovery/start',body={'email':'fixture@example.invalid'})[0]==503
                assert request('POST',package+'/password/recovery/confirm',body={'challengeID':'nonexistent','code':'123456','newPassword':'NewFixturePassword42'})[0]==400
                status,data,_=request('DELETE',package+'/security/sessions/fixture-binding',device);assert status==200 and data['signedOut'] is True,(status,data)
                assert request('GET',package+'/session',device)[0]==401
                print('Local login, device registration, linked-account and credential cases passed')
                status,data,_=request('GET','/api/package/flights/detail?number=HY335&date=2026-11-12&origin=TAS&destination=JED&time=09:30');assert status==200 and data['detail']==flight['details'][0]['expected'],(status,data)
                observed = datetime.fromtimestamp(flight['details'][0]['now'] / 1000, timezone.utc)
                assert data['observedAt'] == observed.isoformat(timespec='milliseconds').replace('+00:00', 'Z'), data
                assert data['detail']['updatedAt'] == flight['details'][0]['expected']['updatedAt'], data
                status,data,_=request('GET','/api/package/flights/detail?number=HY335&date=2026-11-12&origin=TAS&destination=MED&time=09:30');assert status==200 and data=={'detail':None,'reason':'no_match'},(status,data)
                status,data,_=request('GET','/api/package/flights/detail?number=bad');assert status==400,(status,data)
                status,data,_=request('GET','/api/package/flights/recommendations?umrah_origin=TAS&from=2099-01-01&to=2099-01-02');assert status==200 and len(data['recommendations'])==1,(status,data);assert data['recommendations'][0]==flight['recommendations'][0]['expected']
                status,data,_=request('GET','/api/package/flights/calendar?outbound_origin=TAS&outbound_destination=JED&adults=1&from=2099-01-01&to=2099-01-02');assert status==200 and data['ok'],(status,data)
                status,data,_=request('GET','/api/package/storefront/flights?origin=TAS');assert status==200 and data['ok'],(status,data)
                status,data,_=request('POST','/api/package/flights/recommendations/resolve',body={'completeID':'unknown','travelerCount':1,'origin':'TAS','outboundDestination':'JED','returnOrigin':'MED','returnDestination':'TAS'});assert status==404,(status,data)
                query={'legs':[{'origin':'TAS','destination':'JED','departure_date':'2099-01-02'}],'adults':2}
                status,data,_=request('POST','/api/package/flights/search',body=query);assert status==200 and data['cache']['status']=='hit' and len(data['itineraries'])==1,(status,data)
                assert request('POST','/api/package/flights/search',body={**query,'adults':3})[0]==503
                assert request('POST','/api/package/flights/search',body={**query,'adults':10})[0]==400
                status,data,_=request('GET','/api/package/flights/data?'+urllib.parse.urlencode([tuple(pair) for pair in avia['params']]));assert status==200,(status,data)
                expected=avia['expected']['body'].copy();expected['generatedAt']=data['generatedAt'];assert data==expected,(data,expected)
                assert request('GET','/api/package/flights/data?origin=TAS&destination=TAS&departure=2099-01')[0]==400
                assert request('POST','/api/package/flights/data')[0]==405
                status,miss,_=request('POST','/api/package/flights/search',body=ignav['query']);assert status==200,(status,miss)
                expected=json.loads(json.dumps(ignav['expected']));observed=miss['observed_at'];expected['observed_at']=observed
                expected['cache']['cached_at']=observed;expected['cache']['provider_observed_at']=observed
                for itinerary in expected['itineraries']:itinerary['observed_at']=observed
                assert miss==expected,(miss,expected)
                status,hit,_=request('POST','/api/package/flights/search',body=ignav['query']);assert status==200 and hit['cache']['status']=='hit' and hit['itineraries']==miss['itineraries'],(status,hit)
                print('Local flight HTTP cases including Aviasales TypeScript parity passed')
                status,data,_=request('GET','/api/package/primary-hotel?city=Makkah&stars=5');assert status==200 and data['hotelId']=='fixture-hotel' and data['matchType']=='curatedPrimary',(status,data)
                status,data,_=request('GET','/api/package/hotel/fixture-hotel/room-categories');assert status==200 and data['categories'][0]['id']=='fixture-hotel:DOUBLE',(status,data)
                status,data,_=request('GET','/api/package/hotel/fixture-hotel/pricing-sources');assert status==200 and len(data['sources'])==1,(status,data)
                assert request('GET','/api/package/hotel/missing/room-categories')[0]==404
                assert request('POST','/api/package/smart/plan',body={'origin':'JED'})[0]==400
                status,data,_=request('POST','/api/package/storefront/quote',body={'tier':'economy','travelers':2,'rooms':1,'hotelId':'fixture-hotel','hotelNights':7,'flight':{'outboundOrigin':'TAS','outboundDestination':'JED','outboundDate':'2099-01-02','inboundOrigin':'JED','inboundDestination':'TAS','inboundDate':'2099-01-09'},'price':1});assert status==200,(status,data)
                assert data['quote']['totalPackagePrice']==3200,(status,data)
                assert 'snapshot' not in data['quote'] and 'quoteProof' not in data['quote']
                assert request('POST','/api/package/quote',body={})[0]==400
                status,data,_=request('GET','/api/catalog/hotels?city=Makkah');assert status==200 and data['hotels'][0]['price']['nightlyUSD']==90,(status,data)
                print('8 local hotel/package HTTP cases passed')
        finally:config.unlink(missing_ok=True)
if __name__=='__main__':
    main()
    # Keep the existing YAML/quality gate untouched. Run the accumulated
    # migration HTTP suite from the already-invoked test entry point.
    from smoke_migration import main as migration_tests
    migration_tests()
