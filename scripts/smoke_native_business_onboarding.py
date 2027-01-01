#!/usr/bin/env python3
"""Local compiled-WASM HTTP acceptance; no live provider, tokens or D1 bindings.

The positive OTP confirmation uses a seeded SHA-256/PBKDF2 challenge, not a
server OTP bypass. Real email start is intentionally unavailable locally.
"""
import base64,datetime,hashlib,json,subprocess,tempfile,struct,zlib,uuid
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
        config['vars']=dict(KEPLER_ACTIVE_SALE_DOC_KEY='ab'*32,KEPLER_IDENTITY_FIXTURE_MODE='local-fixtures-v1',KEPLER_BUSINESS_FIXTURE_MODE='local-fixtures-v1',KEPLER_BUSINESS_ONBOARDING_FIXTURE_MODE='local-fixtures-v1')
        import master04_providers
        master04_providers.install(tmp,config)
        conf=tmp/'wrangler.json';conf.write_text(json.dumps(config))
        sql=tmp/'seed.sql';seed(sql)
        salt='fixture-native-email-salt'
        digest=base64.urlsafe_b64encode(hashlib.pbkdf2_hmac('sha256',b'012345',salt.encode(),100000)).decode().rstrip('=')
        expires=(datetime.datetime.now(datetime.timezone.utc)+datetime.timedelta(minutes=10)).strftime('%Y-%m-%dT%H:%M:%S.000Z')
        sql.write_text(sql.read_text()+'\n'+(ROOT/'migrations/business09.sql').read_text()+'\n'+(ROOT/'migrations/business10.sql').read_text()
                       +'\n'+'\n'.join((ROOT/'migrations'/name).read_text() for name in
                         ('business11_active_sale.sql','business12_connect.sql','business13_finance.sql','business14_departure_operations.sql','business15_active_sale.sql','business16_customer_journey.sql','business17_manual_departure.sql','business18_supplier.sql','business19_supply.sql','business20_collection.sql','business21_payables.sql','business22_fulfillment.sql','business23_channels.sql','business24_pilot.sql','business25_active_sandbox.sql','business26_team_permissions.sql'))+f"""
        -- Only the local seed uses this synthetic closed reservation. No document or provider setup.
        CREATE TRIGGER fixture_finance_booking AFTER INSERT ON kb_org WHEN NEW.slug='native-travel'
         BEGIN
          INSERT INTO kb_active_sale(org,id,actor,group_id,group_revision,product_id,title,category,start_day,deadline_day,party,unit_minor,capacity,state)
           VALUES(NEW.id,'11111111-1111-4111-a111-111111111111',NEW.owner,'22222222-2222-4222-A222-222222222222',1,
             'fixture','Comfort','Comfort',22000,21990,2,10000,50,'reserved');
         END;
        UPDATE iumrah_client_devices SET is_primary=0 WHERE pilgrim_id=123456;
        UPDATE iumrah_accounts SET locked_until='{expires}' WHERE pilgrim_id=654321;
        INSERT INTO iumrah_client_email_challenges(id,purpose,pilgrim_id,email_normalized,email_display,code_salt,code_hash,expires_at,created_at)
         VALUES('challenge-register-supplier-fixture','verify_email',NULL,'hotel@example.invalid','hotel@example.invalid','{salt}','{digest}','{expires}','{PAST}');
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
            locked=headers('other-fixture-token',device(INSTALL+'b',DEVICE_SECRET))
            for method,path,body in [('POST',ACCOUNT+'/session',{}),('POST',ACCOUNT+'/sessions',{}),
                                     ('POST',BIZ+'access',{}),('GET',BIZ+'organizations',None)]:
                assert call(method,path,body,locked,status=423)['error']=='ACCOUNT_TEMPORARILY_LOCKED'
            wrong=headers('other-fixture-token',device(INSTALL,DEVICE_SECRET))
            call('GET',BIZ+'organizations',headers=wrong,status=401)
            call('POST',ACCOUNT+'/logout',{},locked)
            call('POST',ACCOUNT+'/session',{},locked,status=401)
            first=device('native-registration-device-123','r'*32)
            registration=dict(challengeID='challenge-register-native-fixture',code='012345',firstName='Native',lastName='Tester',password='FixturePassword42',device=first)
            call('POST',ACCOUNT+'/register/confirm',{**registration,'code':'000000'},status=400)
            new=call('POST',ACCOUNT+'/register/confirm',registration)
            assert new['account']['email']=='new@example.invalid'
            assert new['account']['iumrahID'] and new['session']['token']
            call('POST',ACCOUNT+'/register/confirm',registration,status=(400,409))
            a=headers(new['session']['token'],first)
            resumed=call('POST',ACCOUNT+'/session',{},a)
            assert resumed['account']==new['account'] and resumed['expiresAt']==new['session']['expiresAt']
            assert call('POST',ACCOUNT+'/session',{},a)==resumed
            other=device('native-second-device-123','x'*32)
            secondary=call('POST',ACCOUNT+'/login',dict(identifier='new@example.invalid',password=registration['password'],device=other))
            extra=headers(secondary['session']['token'],other)
            sessions=call('POST',ACCOUNT+'/sessions',{},a)
            assert len(sessions['sessions'])==2
            current,target=sessions['sessions']
            assert current['id']==sessions['currentSessionID'] and current['isPrimary'] and current['isCurrent']
            assert not target['isCurrent'] and not target['isPrimary']
            call('POST',ACCOUNT+'/sessions/revoke-others',{},extra,status=403)
            call('POST',ACCOUNT+'/sessions/revoke',dict(sessionID=current['id']),a,status=400)
            call('POST',ACCOUNT+'/sessions/revoke',dict(sessionID=target['id']),a)
            call('POST',ACCOUNT+'/session',{},extra,status=401)
            call('GET',BIZ+'organizations',headers=extra,status=401)
            call('POST',ACCOUNT+'/sessions/revoke-others',{},a)
            assert call('POST',ACCOUNT+'/session',{},a)==resumed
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
            ledger=call('GET',org+'/finance/page/0',headers=a)
            assert ledger['owner'] and ledger['mode']=='owner' and ledger['totals']['cashMinor']==0
            opening=dict(kind='opening',amountMinor=1200,note='Synthetic balance',target=entry['uid'],
                         revision=ledger['revision'],id='aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa')
            recorded=call('POST',org+'/finance/entries',opening,a)
            assert recorded['seq']>0 and call('POST',org+'/finance/entries',opening,a)==recorded
            assert call('GET',org+'/finance',headers=a)['shift']['expectedMinor']==1200
            call('POST',org+'/finance/entries',{**opening,'amountMinor':1500},a,status=409)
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
            cash=call('GET',org+'/finance',headers=b)
            assert not cash['owner'] and cash['totals'] is None and cash['entries']==[]
            call('POST',org+'/finance/entries',{**opening,'revision':cash['revision']},b,status=409)
            def post(actor,kind,n=0,**fields):
                revision=call('GET',org+'/finance/revision',headers=actor)['revision']
                value=dict(id=str(uuid.uuid4()),kind=kind,amountMinor=n,note='',revision=revision,**fields)
                return call('POST',org+'/finance/entries',value,actor)['id']
            sale='11111111-1111-4111-a111-111111111111'
            import master02_team_smoke,master02_partners_smoke,master02_ops_smoke
            master02_team_smoke.exercise(call, org, a, b)
            master02_partners_smoke.exercise(call, org, a, b)
            master02_ops_smoke.exercise(call, org, a, b)
            import master03_inventory_smoke
            master03_inventory_smoke.exercise(call, org, a, b)
            post(a,'policy',target='cashier')
            post(a,'grant',target=cash['uid'])
            assert call('GET',BIZ+'organizations',headers=b)['items'][0]['cashierAssigned']==1
            ref=post(a,'request',5000,saleID=sale)
            queue=call('GET',org+'/finance',headers=b)
            assert queue['cashier'] and queue['pending'][0]['id']==ref
            post(b,'collect',5000,saleID=sale,reference=ref)
            status=call('GET',org+'/active-sales/'+sale+'/status',headers=a)['sale']
            assert status['cashDueMinor']==15000 and status['cashPaidMinor']==5000
            call('GET',org+'/active-sales/'+sale+'/status',headers=b,status=404)
            hand=post(b,'handover',5000,target=entry['uid'])
            post(a,'accept',reference=hand)
            ledger=call('GET',org+'/finance',headers=a)
            assert ledger['totals']['cashMinor']==6200 and ledger['totals']['receivedMinor']==5000
            assert ledger['groups'][0]['dueMinor']==15000 and ledger['shift']['expectedMinor']==6200
            import master03_sale_smoke
            secondary=call('POST',ACCOUNT+'/login',dict(identifier='new@example.invalid',password=registration['password'],device=other))
            phone=headers(secondary['session']['token'],other)
            call('POST',BIZ+'access',{},phone)
            import master06_supplier_smoke
            hotel_device=device('native-supplier-device-123','h'*32)
            hotel_user=call('POST',ACCOUNT+'/register/confirm',dict(registration,device=hotel_device,
                            challengeID='challenge-register-supplier-fixture',firstName='Hotel'))
            hotel=headers(hotel_user['session']['token'],hotel_device)
            hotel_owner=call('POST',BIZ+'access',{},hotel)['account']['uid']
            hotel_command=dict(name='Test Hotel',slug='test-hotel',requestID='unique-hotel-request-01234',
                               workspace=dict(brand,email='hotel@example.invalid'))
            hotel_org=call('POST',BIZ+'organizations',hotel_command,hotel)['items'][0]['id']
            call('GET',org+'/suppliers',headers=b,status=403)
            master06_supplier_smoke.exercise(call,org,a,hotel,hotel_owner,hotel_org)
            master03_sale_smoke.exercise(call,org,a,phone,b,post)
            import master05_cash_smoke
            master05_cash_smoke.exercise(call,org,a,phone,b,sale)
            import master08_collection_smoke
            master08_collection_smoke.exercise(call,org,a,phone,b)
            colleague=device('master-eleven-ios-other-device','k'*32)
            login=call('POST',ACCOUNT+'/login',dict(identifier='user0@example.invalid',password=V['password'],device=colleague))
            another=headers(login['session']['token'],colleague)
            call('GET',org+'/active-sales/clock',headers=another)
            call('POST',org+'/team/'+invite['items'][0]['id']+'/revoke',dict(version=receipt['version']),a)
            call('GET',org+'/planning',headers=b,status=403)
            call('GET',org+'/finance/revision',headers=b,status=403)
            call('GET',org+'/active-sales/'+sale+'/status',headers=b,status=403)
            assert call('POST',ACCOUNT+'/session',{},b)['account']['email']=='user0@example.invalid'
            for employee in (b,another):
                call('GET',org+'/active-sales/clock',headers=employee,status=403)
                call('GET',org+'/active-sales',headers=employee,status=403)
                call('GET',org+'/active-sales/'+sale+'/connect',headers=employee,status=403)
                assert not any(item['id']==created['id'] for item in call('GET',BIZ+'organizations',headers=employee)['items'])
            call('POST',ACCOUNT+'/logout',{},another)
            print('PASS membership removed on two employee devices, personal login preserved')
            master02_ops_smoke.rejoin(call, org, a, b)
            master02_team_smoke.rejoin(call, org, a, b)
            import master09_payables_smoke
            master09_payables_smoke.exercise(call,org,a,phone,b,hotel,hotel_org)
            import master10_fulfillment_smoke
            master10_fulfillment_smoke.exercise(call,org,a,phone,b,hotel,hotel_org)
            call('POST',ACCOUNT+'/logout',{},hotel)
            call('POST',ACCOUNT+'/logout',{},phone)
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
            print('PASS native Rust/WASM onboarding + team + partners + departures + finance HTTP (synthetic OTP, no real provider)')
if __name__=='__main__':main()
