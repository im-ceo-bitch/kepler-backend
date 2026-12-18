#!/usr/bin/env python3
"""HTTP parity/security checks on the built workerd bundle with synthetic D1 data."""
import hashlib,json,subprocess,tempfile,urllib.request
from pathlib import Path
from local_runtime import local_env,local_worker,free_port,open_local
ROOT=Path(__file__).resolve().parents[1]
FIX=ROOT/'tests/fixtures'
def sha(v):return hashlib.sha256(v.encode()).hexdigest()
def main():
    with tempfile.TemporaryDirectory(prefix='kepler-migration-') as tmp:
        tmp=Path(tmp);env=local_env(tmp);config=ROOT/'.kepler-migration.generated.json'
        state=tmp/'state'
        p=json.loads((ROOT/'wrangler.json').read_text());p.pop('build');p['name']='kepler-migration-local'
        p['vars']={'KEPLER_IDENTITY_FIXTURE_MODE':'local-fixtures-v1','KEPLER_CARE_FIXTURE_MODE':'local-fixtures-v1','IUMRAH_SUPERADMIN_LOGIN':'fixture-owner','IUMRAH_SUPERADMIN_PASSWORD':'fixture-initial-password','IUMRAH_SESSION_SECRET':'fixture-session-signing-key-longer-than-32'}
        p['d1_databases']=[{'binding':'HOTELS_DB','database_name':'kepler-migration-hotels','database_id':'00000000-0000-4000-8000-000000000011'},{'binding':'BOOKINGS_DB','database_name':'kepler-migration-bookings','database_id':'00000000-0000-4000-8000-000000000012'}]
        assert not config.exists();config.write_text(json.dumps(p))
        booking='IUM-2026-ABCDEFG';primary='a'*64;proof='b'*64;bad='c'*64;proof2='d'*64
        input=json.loads((FIX/'migration-parity.json').read_text())['itinerary'][0]['booking']
        input['pilgrimProfile']={'email':'test@example.invalid','emailVerifiedAt':'2026-01-01','phone':'+998000000000','phoneVerifiedAt':'2026-01-01'}
        payload=json.dumps(input,separators=(',',':')).replace("'","''")
        hotels=(FIX/'booking-contact-proof-schema.sql').read_text()+'''
CREATE TABLE pilgrim_trips(booking_id TEXT,booking_number INTEGER,pilgrim_id INTEGER);
CREATE TABLE iumrah_account_sessions(token_hash TEXT,pilgrim_id INTEGER,revoked_at TEXT,expires_at TEXT);
'''+f"INSERT INTO pilgrim_trips VALUES('{booking}',12345,42);"
        for i,token,contact in [(1,proof,'test@example.invalid'),(2,bad,'test@example.invalid'),(3,proof2,'other@example.invalid')]:
            hotels+=f"INSERT INTO iumrah_guest_booking_email_challenges(id,email,salt,code_hash,created_at,expires_at,verified_at,verification_token_hash,proof_expires_at) VALUES('p{i}','{contact}','salt','code','2026-01-01','2099-01-01','2026-01-01','{sha(token)}','2099-01-01');"
        hotels+=f"INSERT INTO iumrah_account_sessions VALUES('{sha('account-session-token')}',42,NULL,'2099-01-01');"
        bookings=(FIX/'bookings-schema.sql').read_text()+f"""
INSERT INTO bookings(id,access_token_hash,status,created_at,updated_at,lang,plan_id,total_cents,per_pilgrim_cents,traveler_count,rooms,origin_code,outbound_destination,return_origin,start_date,end_date,payload_json)
 VALUES('{booking}','{sha(primary)}','READY_TO_TRAVEL','2026-01-01','2026-01-01','ru','p',1,1,1,1,'TAS','JED','MED','2026-12-20','2026-12-27','{payload}');
"""
        try:
            for name,data in [('hotels',hotels),('bookings',bookings)]:
                file=tmp/(name+'.sql');file.write_text(data)
                subprocess.run(['wrangler','d1','execute','kepler-migration-'+name,'--local','--persist-to',str(state),'--config',str(config),'--file',str(file)],cwd=ROOT,env=env,check=True,timeout=90)
            with local_worker(ROOT,config,state,env,free_port(),tmp/'worker.log') as base:
                checks=0
                def req(m,path,status,body=None,headers=None,raw=False):
                    nonlocal checks
                    hdr=dict(headers or {})
                    if body is not None:hdr['Content-Type']='application/json'
                    r=urllib.request.Request(base+path,method=m,headers=hdr,data=json.dumps(body).encode() if body is not None else None)
                    with open_local(r,timeout=10) as res:
                        data=res.read();assert res.status==status,(m,path,res.status,status,data[:400]);checks+=1
                        return (data if raw else json.loads(data)),dict(res.headers)
                care='/api/package/care-requests';admin='/api/admin/package/care-requests'
                b={'firstName':'Test','phone':'123','originCode':'tas','timingMode':'flexible_month','preferredMonth':'2027-01','clientRequestID':'aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee','configuration':{'second':2,'first':1}}
                x,_=req('POST',care,201,b);y,_=req('POST',care,200,b);assert x==y
                assert req('POST',care,409,{**b,'phone':'456'})[0]['error']=='CARE_REQUEST_KEY_CONFLICT'
                assert req('POST',care,409,{**b,'source':'telegram'})[0]['error']=='CARE_REQUEST_KEY_CONFLICT'
                req('GET',admin,401)
                _,h=req('POST','/api/auth/staff/login',200,{'login':'fixture-owner','password':'fixture-initial-password'})
                cookie=next(v for k,v in h.items() if k.lower()=='set-cookie').split(';')[0]
                auth={'Cookie':cookie}
                listed,_=req('GET',admin,200,headers=auth);assert len(listed['requests'])==1
                assert listed['requests'][0]['account_id'] is None
                req('PATCH',admin+'/'+x['requestID'],403,{'status':'ready'},{**auth,'Origin':'https://other.invalid'})
                req('PATCH',admin+'/'+x['requestID'],200,{'status':'in-review'},auth)
                assert req('GET',admin+'?status=IN_REVIEW',200,headers=auth)[0]['requests'][0]['id']==x['requestID']
                recovery='/api/package/booking-contact/recover';it='/api/package/booking/'+booking+'/itinerary?lang=ru'
                req('GET',it,401);expected=json.loads((FIX/'migration-parity.json').read_text())['itinerary'][0]['expected']
                actual,_=req('GET',it,200,headers={'X-Booking-Token':primary})
                assert actual['items']==expected['items'] and actual['stayPlan']==expected['stayPlan']
                assert req('GET',it,200,headers={'Authorization':'Bearer account-session-token'})[0]==actual
                token=req('POST',recovery,200,{'bookingNumber':'#12345','verificationToken':proof,'channel':'email'})[0]['accessToken']
                assert len(token)==64 and req('GET',it,200,headers={'X-Booking-Token':token})[0]==actual
                req('POST',recovery,403,{'bookingNumber':12345,'verificationToken':proof,'channel':'email'})
                req('POST',recovery,403,{'bookingNumber':99999,'verificationToken':bad,'channel':'email'})
                req('POST',recovery,403,{'bookingNumber':12345,'verificationToken':bad,'channel':'email'})
                req('POST',recovery,403,{'bookingNumber':12345,'verificationToken':proof2,'channel':'email'})
                req('POST',recovery,400,{'bookingNumber':'x','verificationToken':proof2,'channel':'email'})
                aasa,_=req('GET','/.well-known/apple-app-site-association',200);assert len(aasa['applinks']['details'][0]['components'])==8
                logo,headers=req('GET','/api/package/email-brand/logo.png',200,raw=True);assert logo[:8]==b'\x89PNG\r\n\x1a\n' and headers.get('Content-Type',headers.get('content-type'))=='image/png'
                page,_=req('GET','/h/test%22token',200,raw=True);assert b'iumrahapp://hotel/test%22token' in page
                page,_=req('GET','/booking/'+booking,200,raw=True);assert primary.encode() not in page and b'iumrah://widget/booking/' in page
                print(f'PASS: migration HTTP {checks} requests against built Rust Worker')
        finally:config.unlink(missing_ok=True)
if __name__=='__main__':main()
