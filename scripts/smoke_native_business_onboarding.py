#!/usr/bin/env python3
"""Local compiled-WASM HTTP acceptance; no live provider, tokens or D1 bindings.

The positive OTP confirmation uses a seeded SHA-256/PBKDF2 challenge, not a
server OTP bypass. Real email start is intentionally unavailable locally.
"""
import base64,datetime,hashlib,json,subprocess,tempfile,struct,zlib
from pathlib import Path
from local_runtime import local_env,local_worker,free_port
from test_identity_sql import ROOT,V,INSTALL,DEVICE_SECRET,PAST
from smoke_business02 import seed
import smoke_identity as http

ACCOUNT='/api/business/v1/auth'
BIZ='/api/business/v1/'
def call(method,path,body=None,headers=None,status=200):
    got,data,_=http.request(method,path,headers,body)
    assert got in (status if isinstance(status,tuple) else (status,)),(path,got,data.get('error'))
    return data
def device(install,secret):
    return dict(installationID=install,secret=secret,name='Fixture iPhone',platform='iOS',locale='ru')
def headers(token,dev):
    return {'Authorization':'Bearer '+token,'X-Iumrah-Device-ID':dev['installationID'],'X-Iumrah-Device-Secret':dev['secret']}
def session_end(value):
    return datetime.datetime.fromisoformat(value.replace('Z','+00:00')).timestamp()
def main():
    with tempfile.TemporaryDirectory() as tmp:
        tmp=Path(tmp);env=local_env(tmp)
        config=json.loads((ROOT/'wrangler.json').read_text());config.pop('build')
        config['main']=str(ROOT/'build/index.js')
        config['d1_databases']=[dict(binding='HOTELS_DB',database_name='kb-native-local',database_id='00000000-0000-4000-8000-000000000001')]
        config['vars']=dict(KEPLER_IDENTITY_FIXTURE_MODE='local-fixtures-v1',KEPLER_BUSINESS_FIXTURE_MODE='local-fixtures-v1',KEPLER_BUSINESS_ONBOARDING_FIXTURE_MODE='local-fixtures-v1')
        conf=tmp/'wrangler.json';conf.write_text(json.dumps(config))
        sql=tmp/'seed.sql';seed(sql)
        salt='fixture-native-email-salt'
        digest=base64.urlsafe_b64encode(hashlib.pbkdf2_hmac('sha256',b'012345',salt.encode(),100000)).decode().rstrip('=')
        expires=(datetime.datetime.now(datetime.timezone.utc)+datetime.timedelta(minutes=10)).strftime('%Y-%m-%dT%H:%M:%S.000Z')
        sql.write_text(sql.read_text()+'\n'+(ROOT/'migrations/business09.sql').read_text()+'\n'+(ROOT/'migrations/business10.sql').read_text()+f"""
        UPDATE iumrah_client_devices SET is_primary=0 WHERE pilgrim_id=123456;
        INSERT INTO iumrah_client_email_challenges(id,purpose,pilgrim_id,email_normalized,email_display,code_salt,code_hash,expires_at,created_at)
         VALUES('challenge-register-native-fixture','verify_email',NULL,'new@example.invalid','new@example.invalid','{salt}','{digest}','{expires}','{PAST}');
        INSERT INTO iumrah_client_email_challenges(id,purpose,pilgrim_id,email_normalized,email_display,code_salt,code_hash,expires_at,created_at)
         VALUES('challenge-recovery-native-fixture','reset_password',(SELECT pilgrim_id FROM iumrah_client_account_emails WHERE email_normalized='user0@example.invalid'),'user0@example.invalid','user0@example.invalid','{salt}','{digest}','{expires}','{PAST}');
        """)
        subprocess.run(['wrangler','d1','execute','kb-native-local','--local','--persist-to',str(tmp/'state'),'--config',str(conf),'--file',str(sql)],env=env,cwd=ROOT,check=True,stdout=subprocess.DEVNULL)
        with local_worker(ROOT,conf,tmp/'state',env,free_port(),tmp/'local.log',timeout=60) as base:
            http.BASE=base
            health=call("GET","/__kepler/business-onboarding/health",status=503)
            assert health["schemaReady"] and not health["emailProviderConfigured"]
            assert call('POST',ACCOUNT+'/register/start',{'email':'new@example.invalid','locale':'ru'},status=503)['error']=='EMAIL_DELIVERY_NOT_CONFIGURED'
            first=device('native-registration-device-123','r'*32)
            registration=dict(challengeID='challenge-register-native-fixture',code='012345',firstName='Native',lastName='Tester',password='FixturePassword42',device=first)
            call('POST',ACCOUNT+'/register/confirm',{**registration,'code':'000000'},status=400)
            new=call('POST',ACCOUNT+'/register/confirm',registration)
            assert new['account']['email']=='new@example.invalid'
            assert new['account']['iumrahID'] and new['session']['token']
            call('POST',ACCOUNT+'/register/confirm',registration,status=(400,409))
            a=headers(new['session']['token'],first)
            entry=call('POST',BIZ+'access',{},a)['account']
            assert entry['uid'] and entry['until_s']<=session_end(new['session']['expiresAt'])
            assert call('POST',BIZ+'access',{},a)['account']==entry
            def chunk(kind,data):
                value=kind+data
                return struct.pack('>I',len(data))+value+struct.pack('>I',zlib.crc32(value)&0xffffffff)
            png=b'\x89PNG\r\n\x1a\n'+chunk(b'IHDR',struct.pack('>IIBBBBB',1,1,8,6,0,0,0))+chunk(b'IDAT',zlib.compress(b'\x00\x10\x20\x30\xff'))+chunk(b'IEND',b'')
            brand=dict(country='UZ',city='Tashkent',currency='UZS',email='agency@example.invalid',phone='+998901234567',accent='#176B52',logo=base64.b64encode(png).decode())
            command=dict(name='Native Travel',slug='native-travel',requestID='unique-native-request-01234',workspace=brand)
            assert call('GET',BIZ+'organizations/domain-availability/native-travel',headers=a)['available']
            call('POST',BIZ+'organizations',{**command,'workspace':{**brand,'logo':'invalid'}},a,status=400)
            created=call('POST',BIZ+'organizations',command,a)['items'][0]
            assert call('POST',BIZ+'organizations',command,a)['items'][0]['id']==created['id']
            org= BIZ+'organizations/'+created['id']
            listed=call('GET',BIZ+'organizations',headers=a)['items'][0]
            assert listed['legal']=='unverified' and listed['workspaceReady']==1
            assert not call('GET',BIZ+'organizations/domain-availability/native-travel',headers=a)['available']
            call('POST',BIZ+'organizations',{**command,'requestID':'another-native-request-1234','slug':'another-native'},a,status=409)
            record=call('GET',org+'/branding',headers=a)['items'][0]
            assert record['version']==1 and record['payload']==brand
            changed={**brand,'accent':'#B83356'}
            assert call('PUT',org+'/branding',{'version':1,'workspace':changed},a)['items'][0]['version']==2
            call('PUT',org+'/branding',{'version':1,'workspace':brand},a,status=409)
            assert call('GET',org+'/branding',headers=a)['items'][0]['payload']==changed
            call('POST',BIZ+'organizations',{**command,'legal':'verified'},a,status=400)
            call('GET',org+'/planning',headers=a)
            second=device(INSTALL,DEVICE_SECRET)
            signed=call('POST',ACCOUNT+'/login',dict(identifier='user0@example.invalid',password=V['password'],device=second))
            b=headers(signed['session']['token'],second)
            assert call('POST',BIZ+'access',{},b)['account']['uid']!=entry['uid']
            call('GET',org+'/team',headers=b,status=403)
            call('GET',org+'/branding',headers=b,status=403)
            invite=call('POST',org+'/invites',dict(role='operator'),a)
            receipt=call('POST',BIZ+'accept',dict(token=invite['invitationToken']),b)['items'][0]
            assert receipt['org']==created['id'] and receipt['role']=='operator'
            assert call('POST',BIZ+'accept',dict(token=invite['invitationToken']),b)['items'][0]==receipt
            member_brand=call('GET',org+'/branding',headers=b)['items'][0]['payload']
            assert member_brand['accent']==changed['accent'] and not member_brand['email'] and not member_brand['phone']
            call('PUT',org+'/branding',{'version':2,'workspace':brand},b,status=403)
            call('POST',BIZ+'organizations',{**command,'requestID':'member-native-request-1234','slug':'member-native'},b,status=409)
            call('GET',org+'/planning',headers=b)
            call('POST',org+'/team/'+invite['items'][0]['id']+'/revoke',dict(version=receipt['version']),a)
            call('GET',org+'/planning',headers=b,status=403)
            recovery=dict(challengeID='challenge-recovery-native-fixture',code='012345',newPassword='RecoveredFixture42')
            call('POST',ACCOUNT+'/recovery/confirm',{**recovery,'code':'000000'},status=400)
            assert call('POST',ACCOUNT+'/recovery/confirm',recovery)['sessionsRevoked']
            call('POST',ACCOUNT+'/recovery/confirm',recovery,status=400)
            call('POST',BIZ+'access',{},b,status=401)
            call('POST',ACCOUNT+'/login',dict(identifier='user0@example.invalid',password=V['password'],device=second),status=401)
            assert call('POST',ACCOUNT+'/login',dict(identifier='user0@example.invalid',password=recovery['newPassword'],device=second))['ok']
            call('POST',ACCOUNT+'/logout',{},a)
            call('GET',BIZ+'organizations',headers=a,status=401)
            assert call('POST',ACCOUNT+'/login',dict(identifier='new@example.invalid',password=registration['password'],device=first))['ok']
            print('PASS native Rust/WASM onboarding HTTP (synthetic OTP, no real provider)')
if __name__=='__main__':main()
