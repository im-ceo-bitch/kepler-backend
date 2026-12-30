"""Run locally after worker-build --release. No cloud bindings or actual clients."""
from pathlib import Path
import json, os, sys, uuid
ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0,str(ROOT/"scripts"))
import smoke_native_business_onboarding as fixture
from smoke_native_business_onboarding import call
from unittest.mock import patch

def check(org,a,phone,b):
    path=org+"/active-sales"
    initial=call("GET",org+"/finance",headers=a)
    cap=os.environ.get("SALE_SANDBOX_CAPTURE")
    def record(snapshot):
        if cap:
            with open(cap, 'a', encoding='utf8') as f:
                print(json.dumps(snapshot,ensure_ascii=False),file=f)
    def sample_id():
        return "f17e5a1e"+str(uuid.uuid4())[8:]
    def new(mode,party):
        body=dict(id=sample_id(),mode=mode,party=party)
        d=call('POST',path+'/sandbox',body,a)
        assert d == call('POST',path+'/sandbox',body,phone)
        assert d['sale']['id']==body['id'] and d['sandbox']['mode']==mode and d['sale']['revision']==1
        record(d)
        return d
    def advance(snapshot,action,actor=a,**fields):
        url=path+'/'+snapshot['sale']['id']
        command=dict(id=str(uuid.uuid4()),action=action,expectedRevision=snapshot['sale']['revision'],**fields)
        assert action in snapshot['sandbox']['allowed'],snapshot['sandbox']['allowed']
        reply=call('PUT',url+'/sandbox',command,actor)
        assert reply['sale']['revision']==command['expectedRevision']+1
        assert reply['sandbox']['history'][-1]['id']==command['id']
        if action in ['cash','online','close']:
            assert reply == call('PUT',url+'/sandbox',command,phone)
            call('PUT',url+'/sandbox',dict(command,id=str(uuid.uuid4())),a,status=409)
            call('PUT',url+'/sandbox',dict(command,action='cancel',amountMinor=5),a,status=(422,409))
        assert call('GET',url+'/status',headers=phone)['sale']==reply['sale']
        record(reply)
        return reply
    bad=dict(id=sample_id(),mode='manual',party=1)
    call('POST',path+'/sandbox',dict(bad,phone='placeholder'),a,status=422)
    call('POST',path+'/sandbox',dict(bad,party=21),a,status=422)
    call('POST',path+'/sandbox',bad,status=401)
    cancelled=advance(new("manual",1),"cancel")
    assert not cancelled["sandbox"]["allowed"]
    totals=[0,0,0]
    for mode,party in [('manual',1),('hybrid',3),('iumrah',2)]:
        before=call('GET',path+'/clock',headers=phone)['revision']
        s=new(mode,party)
        url=path+'/'+s['sale']['id']
        assert call('GET',path+'/clock',headers=phone)['revision']>before
        assert call('GET',url,headers=phone)==s
        call('GET',url,headers=b,status=(403,404))
        call('GET',url+'/status',headers=b,status=(403,404))
        assert all(x['id']!=s['sale']['id'] for x in call('GET',path,headers=b)['items'])
        assert any(x['id']==s['sale']['id'] for x in call('GET',path,headers=phone)['items'])
        def reject(action,expected=None,status=409,**fields):
            body=dict(id=str(uuid.uuid4()),expectedRevision=expected or s['sale']['revision'],action=action,**fields)
            call('PUT',url+'/sandbox',body,phone,status=status)
        reject("reserve")
        reject("contact",phone='rejected',status=422)
        s=advance(s,"contact",phone)
        for j in range(1,party+1):
            s=advance(s,"verify",slot=j)
        clients=call("GET",path+"/clients/0",headers=phone)
        assert sum(1 for x in clients["items"] if x['saleID']==s['sale']['id'])==party
        assert not any(x['saleID']==s['sale']['id'] for x in call('GET',path+'/clients/0',headers=b)['items'])
        s=advance(s,'reserve')
        reject("cash",amountMinor=s["sale"]["totalMinor"]+1)
        reject("cash",amountMinor=-100,status=422)
        reject("close")
        s=advance(s,"cash",amountMinor=50_000)
        if mode!='iumrah': s=advance(s,"direct")
        if mode!='manual':
            for action in ("order","confirm","pay"):
                s=advance(s,action)
            reject("documents")
            s=advance(s,"reconcile")
        else:
            reject('order')
        for action in ("documents","gather","depart","return"):
            s=advance(s,action)
        reject("audit")
        s=advance(s,"online",phone,amountMinor=s['sale']['cashDueMinor'])
        s=advance(s,"audit")
        s=advance(s,"close")
        assert s["sale"]["cashDueMinor"]==0 and not s['sandbox']['allowed']
        assert s['sandbox']['profitMinor']==party*{'manual':50_000,'hybrid':49_790,'iumrah':49_000}[mode]
        assert call('GET',url,headers=phone)==s
        reject('cash',amountMinor=1)
        end=call("GET",org+"/finance",headers=phone)
        assert end['totals']==initial['totals'] and end['revision']==initial['revision']
        for i,key in enumerate(['directMinor','platformMinor','feeMinor']):
            totals[i]+=s['sandbox'][key]
            assert end['sandbox'][key]==totals[i]
        print('PASS',mode,party,'passengers, closed, margin cents',s['sandbox']['profitMinor'],flush=True)
    other=call('GET',org+'/finance',headers=b)
    assert not other.get('sandbox') or other['sandbox']['bookings']==0
    summary=end['sandbox']
    assert (summary['bookings'],summary['closed'],summary['cashMinor'],summary['onlineMinor'],summary['dueMinor'])==(3,3,150000,750000,0)
    print("PASS sale clock, retry, isolation, devices, client directory and separate totals")

def run():
    # Add the new, additive schema to a disposable local copy of the existing
    # native login fixture. This does not change the normal release smoke suite.
    import master06_supplier_smoke
    class Finished(Exception): pass
    import subprocess
    standard_run=subprocess.run
    def execute(args,*a,**kw):
        if isinstance(args,list) and args[:3]==['wrangler','d1','execute'] and '--file' in args:
            path=Path(args[args.index('--file')+1])
            with path.open('a') as f:
                f.write('\n'+(ROOT/'migrations/business25_active_sandbox.sql').read_text()+'\n')
        return standard_run(args,*a,**kw)
    def supplier(_call,org,desktop,*args):
        # Obtain the second session with the deterministic fixture device
        # by recording its public, synthetic session bootstrap.
        check(org,desktop,actors['phone'],actors['other'])
        raise Finished()
    actors={}
    def observe(method,path,body=None,headers=None,status=200):
        if path.endswith('/access') and headers:
            device=headers['X-Iumrah-Device-ID']
            if device=='native-second-device-123': actors['phone']=headers
            if device==fixture.INSTALL: actors['other']=headers
        return call(method,path,body,headers,status)
    with patch.object(subprocess,'run',execute),patch.object(fixture,'call',observe),patch.object(master06_supplier_smoke,'exercise',supplier):
        try: fixture.main()
        except Finished: return
        raise AssertionError('missing sandbox test fixture')
if __name__=='__main__':
    if not __debug__: raise SystemExit('Assertions must be enabled')
    run()
