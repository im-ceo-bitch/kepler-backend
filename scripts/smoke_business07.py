"""Run only against temporary Wrangler local D1. No external delivery."""
import json, subprocess, tempfile, hmac, time
from pathlib import Path
from local_runtime import local_env, local_worker, free_port
from test_identity_sql import ROOT, FIX
import smoke_identity as http

S='/api/admin/hotels/security/sessions'
A='/api/auth/staff'
H='X-Iumrah-Business-Session'
owner='local-test'
password='example-only-123!'
def run():
    def call(method,path,status,headers=None,body=None):
        code,value,meta=http.request(method,path,headers,body)
        assert code==status,(method,path,code,value.get('error'))
        assert meta.get('cache-control')=='no-store'
        return value,meta
    def login():
        _,meta=call('POST',A+'/login',200,{},dict(login=owner,password=password))
        assert 'Max-Age=604800' in meta['set-cookie']
        h={'Cookie':meta['set-cookie'].split(';')[0]}
        user=call('GET',A+'/session',200,h)[0]['user']
        assert user['login']==owner and user['displayName'] and user['role']=='superadmin'
        return h
    def device(n):
        return dict(installationID='00000000-0000-4000-8000-'+str(n).zfill(12),
                    installationSecret=str(n)*43,platform='iOS',deviceName='Test')
    def register(n,primary):
        h=login()
        value=call('POST',S+'/register',201,h,device(n))[0]
        cur=value['currentSession']
        assert cur['id'] and cur['isCurrent'] and cur['isPrimary']==primary
        assert set(cur)==set('id deviceID deviceName deviceModel hardwareIdentifier platform osName osVersion appVersion appBuild locale timeZone city countryCode isCurrent isPrimary trusted trustLevel createdAt lastActiveAt expiresAt'.split())
        retry=call('POST',S+'/register',200,h,device(n))[0]
        assert retry['sessionToken']==value['sessionToken'] and retry['currentSession']['id']==cur['id']
        call('GET',S,401,h)
        h[H]=value['sessionToken']
        call('POST',S+'/register',200,h,device(n))
        call('POST',S+'/register',401,h,device(n+1))
        return h,cur['id']
    call('POST',A+'/login',401,{},dict(login=owner,password='incorrect'))
    a,x=register(1,True)
    b,y=register(2,False)
    root='/api/admin/hotels/'
    chats=root+'chats'
    call('GET',chats,401,{})
    call('GET',chats,401,dict(a,**{H:b[H]}))
    call('GET',chats,403,dict(a,Origin='https://invalid.example'))
    call('GET',chats+'/unknown/messages',404,a)
    call('GET',chats+'/care-pilgrim:14/messages',404,a)
    assert len(call('GET',chats,200,a)[0]['threads'])==2
    p=chats+'/trip1/messages'
    call('GET',p+'?after=-1',400,a)
    delta=call('GET',p+'?after=0',200,a)[0]
    assert [r['body'] for r in delta['messages']]==['one','two'] and delta['bookingID']=='care-pilgrim:12'
    scope=delta['scopeVersion']
    assert call('GET',chats+'/care-pilgrim%3A12/messages?after=2&scope=old',200,a)[0]['reset']
    read=chats+'/trip1/read?through=1&scope='
    call('POST',read+'old',409,a)
    call('POST',read+scope,200,a)
    assert [m['readByStaff'] for m in call('GET',p,200,a)[0]['messages']]==[True,False]
    msg=dict(body='reply',clientMessageID='staff-id')
    call('POST',p,400,a,{})
    first=call('POST',p,201,a,msg)[0]['message']
    assert call('POST',p,200,a,msg)[0]['message']==first
    call('POST',p,409,a,dict(msg,body='conflict'))
    assert len(call('GET',p+'?after=2&scope='+scope,200,a)[0]['messages'])==1
    assert len(call('GET',chats+'/other/messages',200,a)[0]['messages'])==1
    import urllib.request,base64
    jpeg=base64.b64decode("/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEw8UHRofHh0aHBwgJC4nICIsIxwcKDcpLDAxNDQ0Hyc5PTgyPC4zNDL/2wBDAQkJCQwLDBgNDRgyIRwhMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjL/wAARCAABAAEDASIAAhEBAxEB/8QAFQABAQAAAAAAAAAAAAAAAAAAAAj/xAAUEAEAAAAAAAAAAAAAAAAAAAAA/8QAFAEBAAAAAAAAAAAAAAAAAAAAAP/EABQRAQAAAAAAAAAAAAAAAAAAAAD/2gAMAwEAAhEDEQA/AJ/AB//Z")
    def upload(data):
        return http.open_local(urllib.request.Request(http.BASE+chats+'/trip1/attachments',data=data,headers=dict(a,**{'Content-Type':'image/jpeg'})),timeout=5)
    with upload(b'bad'*32) as res:assert res.status==422
    with upload(jpeg) as res:
        assert res.status==201,res.status
        url=json.loads(res.read())['message']['attachmentURL']
    with http.open_local(urllib.request.Request(http.BASE+url,headers=a),timeout=5) as res:
        assert res.status==200 and res.headers['Content-Type']=='image/jpeg' and res.read()==jpeg
    call('GET',chats+'/other/media/'+url.split('/')[-1],404,a)
    call('GET',url,401,{})
    print('PASS JPEG local R2 roundtrip and access isolation')
    device_body=dict(deviceToken='a'*64,environment='development',soundMode='iumrah')
    call('POST',root+'push/devices',400,a,dict(device_body,soundMode='bad'))
    assert not call('POST',root+'push/devices',200,a,device_body)[0]['ready']
    assert not call('GET',root+'push/status',200,a)[0]['configured']
    call('POST',root+'push/test',503,a)
    print('PASS staff inbox, grouping, read bounds, idempotency, isolation and push preferences')

    call('GET',S,401,dict(a,**{H:b[H]}))
    call('DELETE',S+'/'+x,403,b)
    call('POST',S+'/'+y+'/approve',403,dict(a,Origin='https://invalid.example'))
    call('POST',S+'/'+y+'/approve',200,a)
    sessions=call('GET',S,200,a)[0]['sessions']
    assert len(sessions)==2 and all(row['trusted'] for row in sessions)
    assert len(call('GET',S.replace('/sessions','/events?limit=1'),200,a)[0]['events'])==1
    call('DELETE',S+'/'+y,200,a)
    call('GET',A+'/session',401,b)
    call('POST',S+'/register',401,dict(b,**{'X-Iumrah-Business-Reauthenticated':'1'}),device(2))
    b,y=register(2,False)

    call('DELETE',S+'/others',200,a)
    call('GET',S,401,b)
    assert call('DELETE',S+'/current',200,a)[0]['signedOut']
    call('GET',A+'/session',401,a)
    c,_=register(1,True)
    call('POST',A+'/logout',200,c)
    call('GET',S,401,c)
    call('GET',A+'/session',401,c)
    d,_=register(1,True)
    reset=dict(email='owner@example.invalid',challengeID='a'*48,code='012345',password='changed-test-only!')
    call('POST',A+'/recovery/start',503,{},dict(email=reset['email']))
    call('POST',A+'/recovery/confirm',400,{},dict(reset,code='111111'))
    call('POST',A+'/recovery/confirm',200,{},reset)
    call('POST',A+'/recovery/confirm',400,{},reset)
    call('GET',S,401,d)
    call('GET',chats,401,d)
    call('GET',A+'/session',401,d)
    call('POST',A+'/login',401,{},dict(login=owner,password=password))
    call('POST',A+'/login',200,{},dict(login=owner,password=reset['password']))
    print('PASS Business 01 local staff, retry, header binding, approval, revocation, events, re-login, logout')

if __name__=='__main__':
    with tempfile.TemporaryDirectory() as tmp:
        tmp=Path(tmp)
        env=local_env(tmp)
        cfg=json.loads((ROOT/'wrangler.json').read_text())
        cfg.pop('build')
        cfg['main']=str(ROOT/'build/index.js')
        cfg['d1_databases']=[dict(binding='BOOKINGS_DB',database_name='kb-local',database_id='00000000-0000-4000-8000-000000000002')]
        cfg['d1_databases'].append(dict(binding='HOTELS_DB',database_name='local-inbox',database_id='00000000-0000-4000-8000-000000000001'))
        cfg['r2_buckets']=[dict(binding='HOTELS_MEDIA',bucket_name='inbox-local')]
        cfg['vars']=dict(IUMRAH_ADMIN_RECOVERY_EMAIL='owner@example.invalid',RESEND_API_KEY='no-delivery-fixture',KEPLER_IDENTITY_FIXTURE_MODE='local-fixtures-v1',KEPLER_BUSINESS_FIXTURE_MODE='local-fixtures-v1',IUMRAH_SUPERADMIN_LOGIN=owner,IUMRAH_SUPERADMIN_PASSWORD=password,IUMRAH_SESSION_SECRET='fixture-business-session-test-only-123456')
        config=tmp/'wrangler.json'
        config.write_text(json.dumps(cfg))
        sql=tmp/'seed.sql'
        sql.write_text((FIX/'bookings-schema.sql').read_text()+'\n'+(ROOT/'migrations/business01.sql').read_text())
        message='staff-recovery-v1:owner@example.invalid:'+('a'*48)+':012345'
        digest=hmac.digest(cfg['vars']['IUMRAH_SESSION_SECRET'].encode(),message.encode(),'sha256').hex()
        with sql.open('a') as f:
            f.write(f"\nINSERT INTO staff_recovery_state(id,challenge_id,code_hash,expires_at) VALUES(1,'{'a'*48}','{digest}',{int(time.time()*1000)+600000});\n")
        subprocess.run(['wrangler','d1','execute','kb-local','--local','--persist-to',str(tmp/'state'),'--config',str(config),'--file',str(sql)],env=env,cwd=ROOT,check=True)
        sql.write_text((ROOT/'migrations/baseline/HOTELS_DB.sql').read_text()+'\n'+(ROOT/'migrations/business07.sql').read_text()+"""
INSERT INTO pilgrims(id,first_name,last_name,display_name) VALUES(12,'A','B','A B');
INSERT INTO iumrah_accounts(pilgrim_id,password_salt,password_hash,activated_at,password_updated_at) VALUES(12,'x','y','0','0');
INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id) VALUES('t1','trip1',12),('t2','trip2',12);
INSERT INTO business_chat_threads(booking_id) VALUES('trip1'),('trip2'),('other');
INSERT INTO business_chat_messages(id,booking_id,sender_type,body,read_by_staff) VALUES('a','trip1','client','one',0),('b','trip2','client','two',0),('c','other','client','three',0);
""")
        subprocess.run(['wrangler','d1','execute','local-inbox','--local','--persist-to',str(tmp/'state'),'--config',str(config),'--file',str(sql)],env=env,cwd=ROOT,check=True,stdout=subprocess.DEVNULL)
        with local_worker(ROOT,config,tmp/'state',env,free_port(),tmp/'local.log',timeout=35) as base:
            http.BASE=base
            run()
