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
        # Full existing synthetic schemas: booking control uses owners, ledger, receipts and lock.
        hotels='\n'.join((FIX/name).read_text() for name in ('hotels-schema.sql','hotel-catalog-schema.sql','booking-contact-proof-schema.sql','booking-identity-schema.sql'))+f"""
INSERT INTO pilgrims(id,first_name,last_name) VALUES(42,'Fixture','Owner'),(43,'Fixture','Friend');
INSERT INTO pilgrim_trips(id,booking_id,booking_number,pilgrim_id,status) VALUES('itinerary','{booking}',12345,42,'ready_to_travel'),('reward','IUM-2026-GIFT234',12346,42,'payment_pending'),('editable','IUM-2026-EDIT234',12347,42,'availability_check');
INSERT INTO iumrah_identity_confirmations(id,booking_id,identity_fingerprint,status,created_at,updated_at) VALUES('identity','IUM-2026-GIFT234','fixture-fingerprint','confirmed','2026-01-01','2026-01-01');
INSERT INTO iumrah_friends_credit_ledger VALUES('opening',42,200,'fixture','fixture-opening',NULL,'2026-01-01');
INSERT INTO iumrah_friends_gifts(id,gift_token,referrer_pilgrim_id,position,created_at) VALUES('gift','IUMG-ABC234XYZ',43,1,'2026-01-01');
INSERT INTO hotels(id,slug,name,city,stars,status) VALUES('fixture-hotel','fixture-hotel','Fixture Hotel','Makkah',5,'published');
INSERT INTO hotel_room_categories(id,hotel_id,category,display_name,max_guests,bed_configuration,position) VALUES('fixture-hotel:DOUBLE','fixture-hotel','DOUBLE','Double Room',2,'1 King Bed',1);
"""
        for i,token,contact in [(1,proof,'test@example.invalid'),(2,bad,'test@example.invalid'),(3,proof2,'other@example.invalid')]:
            hotels+=f"INSERT INTO iumrah_guest_booking_email_challenges(id,email,salt,code_hash,created_at,expires_at,verified_at,verification_token_hash,proof_expires_at) VALUES('p{i}','{contact}','salt','code','2026-01-01','2099-01-01','2026-01-01','{sha(token)}','2099-01-01');"
        hotels+=f"INSERT INTO iumrah_account_sessions(token_hash,pilgrim_id,created_at,expires_at,last_used_at) VALUES('{sha('account-session-token')}',42,'2026-01-01','2099-01-01','2026-01-01');"
        hotels+=f"INSERT INTO iumrah_account_sessions(token_hash,pilgrim_id,created_at,expires_at,last_used_at) VALUES('{sha('other-account-token')}',43,'2026-01-01','2099-01-01','2026-01-01');"
        hotels+=f"INSERT INTO iumrah_client_devices(id,pilgrim_id,installation_id,secret_hash,created_at,first_seen_at,last_seen_at,is_primary) VALUES('friends-device',42,'fixture-installation-42','{sha('abcdefghijklmnopqrstuvwxyz012345')}','2026-01-01','2026-01-01','2026-01-01',1);"
        hotels+=f"INSERT INTO iumrah_client_session_bindings(session_id,token_hash,pilgrim_id,device_id,created_at,last_seen_at) VALUES('friends-session','{sha('account-session-token')}',42,'friends-device','2026-01-01','2026-01-01');"
        bookings=(FIX/'bookings-schema.sql').read_text()+f"""
INSERT INTO bookings(id,access_token_hash,status,created_at,updated_at,lang,plan_id,total_cents,per_pilgrim_cents,traveler_count,rooms,origin_code,outbound_destination,return_origin,start_date,end_date,payload_json)
 VALUES('{booking}','{sha(primary)}','READY_TO_TRAVEL','2026-01-01','2026-01-01','ru','p',1,1,1,1,'TAS','JED','MED','2026-12-20','2026-12-27','{payload}');
"""
        for bid,status in [('IUM-2026-GIFT234','PAYMENT_PENDING'),('IUM-2026-EDIT234','AVAILABILITY_CHECK'),('IUM-2026-EDIT235','NEW')]:
            p=json.dumps({'totalUsd':2500,'input':{'includeMadinah':False},'selection':{'flightID':'fixture'},'pilgrimProfile':{'email':'owner@example.invalid','emailVerifiedAt':'2026-01-01'},'includedServices':['visa']})
            bookings+=f"INSERT INTO bookings(id,access_token_hash,status,created_at,updated_at,lang,plan_id,total_cents,per_pilgrim_cents,traveler_count,rooms,origin_code,outbound_destination,return_origin,start_date,end_date,payload_json) VALUES('{bid}','{sha(primary)}','{status}','2026-01-01','2026-01-01','ru','p',250000,250000,1,1,'TAS','JED','JED','2026-12-20','2026-12-27','{p}');"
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
                # Booking mutations and Friends, with real D1 operations.
                editable='/api/package/booking/IUM-2026-EDIT234';reward='/api/package/booking/IUM-2026-GIFT234'
                booking_auth={'X-Booking-Token':primary};account={'Authorization':'Bearer account-session-token'}
                other={'Authorization':'Bearer other-account-token'}
                device={**account,'X-Iumrah-Device-Id':'fixture-installation-42','X-Iumrah-Device-Secret':'abcdefghijklmnopqrstuvwxyz012345'}
                req('PATCH',editable+'/contact',404,{'telegram':'@a'})
                req('PATCH',editable+'/contact',200,{'telegram':'@a','whatsapp':'+123'},booking_auth)
                changed,_=req('PATCH',editable+'/customization',200,{'esim':False,'ziyaratMadinah':True},account)
                assert changed['customization']=={'ziyaratMakkah':True,'ziyaratMadinah':False,'esim':False}
                req('PATCH',editable,409,{'role':'madinah','hotelId':'fixture-hotel'},account)
                changed,_=req('PATCH',editable,200,{'hotelId':'fixture-hotel','roomCategory':'DOUBLE','roomName':'not canonical'},account)
                assert changed['hotelSelection']['roomName']=='Double Room'
                req('PATCH',reward,409,{'hotelId':'fixture-hotel'},account)
                req('DELETE',reward,409,headers=account)
                req('GET',reward+'/friends',404,headers=other)
                guest_summary,_=req('GET',reward+'/friends',200,headers=booking_auth);assert guest_summary['availableCreditUsd']==0
                owner_summary,_=req('GET',reward+'/friends',200,headers=account);assert owner_summary['availableCreditUsd']==200 and owner_summary['maxDiscountUsd']==200
                req('POST',reward+'/friends/credit',403,{'amountUsd':100},{**other,**booking_auth})
                req('POST',reward+'/friends/credit',400,{'amountUsd':99},account)
                spent,_=req('POST',reward+'/friends/credit',200,{'amountUsd':100},account);assert spent['payableUsd']==2400 and spent['availableCreditUsd']==100
                again,_=req('POST',reward+'/friends/credit',200,{'amountUsd':100},account);assert again==spent
                redeemed,_=req('POST',reward+'/friends/redeem',200,{'code':'IUMG-ABC234XYZ'},account);assert redeemed['payableUsd']==2300 and redeemed['remainingAllowanceUsd']==0
                again,_=req('POST',reward+'/friends/redeem',200,{'code':'IUMG-ABC234XYZ'},account);assert again==redeemed
                dashboard='/api/package/client/account/friends'
                req('GET',dashboard,428,headers=account)
                req('GET',dashboard,403,headers={**device,'X-Iumrah-Device-Secret':'bad-secret'})
                friends,_=req('GET',dashboard,200,headers=device);assert len(friends['gifts'])==3 and friends['availableCreditUsd']==100
                again,_=req('GET',dashboard,200,headers=device);assert again['gifts']==friends['gifts'] and again['invitation']==friends['invitation']
                landing,headers=req('GET','/ref/'+friends['invitation']['code'],200,raw=True);assert b'iumrahapp://referral/' in landing and 'text/html' in next(v for k,v in headers.items() if k.lower()=='content-type')
                req('DELETE','/api/admin/package/booking/IUM-2026-EDIT234',401)
                req('DELETE','/api/admin/package/booking/IUM-2026-EDIT234',409,headers=auth)
                req('DELETE',editable,200,headers=account)
                req('PATCH',editable+'/contact',404,{'telegram':'@a'},booking_auth)
                req('DELETE',editable,404,headers=booking_auth)
                req('DELETE','/api/catalog/hotels/client/bookings/IUM-2026-EDIT235',200,headers=booking_auth)
                print(f'PASS: migration HTTP {checks} requests against built Rust Worker')
        finally:config.unlink(missing_ok=True)
if __name__=='__main__':main()
