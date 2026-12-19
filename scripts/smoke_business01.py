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
        with local_worker(ROOT,config,tmp/'state',env,free_port(),tmp/'local.log',timeout=35) as base:
            http.BASE=base
            run()
