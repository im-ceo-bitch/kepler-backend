"""Compiled local Worker with intercepted providers. No raw credentials in assertions."""
import base64
import json
import re
from concurrent.futures import ThreadPoolExecutor

ROOT='/api/business/v1/trip-access/'

def exercise(call,invite,org,phone,path,detail,jpeg,desktop):
    import master11_devices_smoke as devices
    assert re.fullmatch(r'https://iumrah\.app/connect#invite=[a-zA-Z0-9_-]{43}',invite['url'])
    token=invite['url'].split('#invite=')[1]
    def request(op,key=token,body=None,status=200):
        return call('POST',ROOT+op,body or {},{'Authorization':'Bearer '+key},status)
    tick=call('GET','/__test/tick')
    assert tick['email']==1 and tick['sms']==1 and tick['ok'],tick
    assert call('GET','/__test/tick')==tick
    devices.invitations(call,path,phone,desktop)
    before_codes=call('GET','/__test/tick')['codes']
    before=request('preview')
    assert set(before)=={'ok','title','startDay','party','category','expires','state'} and before['party']==3
    request('preview','A'*43,status=410)
    request('status',status=401)
    request('preview',body={'slot':1},status=400)
    call('POST',ROOT+'preview',{}, {'Origin':'https://other.invalid','Authorization':'Bearer '+token},403)
    call('POST',ROOT+'preview?invite=blocked',{},status=400)
    request('preview',body={'any':'a'*2200},status=413)
    who=dict(firstName='Aziz',lastName='Tester',passport='TEST0001',channel='email')
    request('challenge',body=dict(who,firstName='Salim'),status=403)
    request('challenge',body=dict(who,email='another@example.invalid'),status=400)
    assert not call('GET','/__test/code')['code']
    def start(values):
        j=request('challenge',body=values)
        code=call('GET','/__test/code')['code']
        assert code and len(code)==6 and set(j)=={'challenge','ok','expires'}
        return dict(challenge=j['challenge'],code=code)
    c=start(who)
    request('challenge',body=who,status=429)
    wrong=dict(c,code=str((int(c['code'])+1)%1000000).zfill(6))
    request('verify',body=wrong,status=403)
    request('verify',key='B'*43,body=c,status=403)
    def confirm(_):
        return request('verify',body=c,status=(200,403))
    with ThreadPoolExecutor(max_workers=2) as pool:
        verified=list(pool.map(confirm,range(2)))
    assert sum('access' in item for item in verified)==1
    key=next(item['access'] for item in verified if 'access' in item)
    request('verify',body=c,status=403)
    view=request('status',key)
    assert (view['totalMinor'],view['paidMinor'],view['dueMinor'])==(450000,300000,150000)
    booking=detail
    detail=view['journey']
    assert detail['bus']=='Bus 17' and detail['makkahRoom']=='101' and detail['madinahRoom']=='301'
    assert not any(k in json.dumps(view) for k in ['Aziz','Ilhom','TEST000','backupPhone','example.invalid','actor'])
    doc=detail['documents'][0]
    params=dict(kind=doc['kind'],version=doc['version'])
    request('document',body=params,status=401)
    request('document',key,dict(params,slot=2),400)
    request('document',key,dict(params,kind='passport'),400)
    request('document',key,dict(params,version=params['version']-1),404)
    pdf=request('document',key,params)
    assert base64.b64decode(pdf['pdf']).startswith(b'%PDF-')
    other=start(dict(who,firstName='ilhom',passport='test0002',channel='sms'))
    key2=request('verify',body=other)['access']
    assert not request('status',key2)['journey']['documents']
    request('document',key2,params,404)
    request('logout',key2)
    request('status',key2,status=401)
    last=start(dict(who,firstName='Salim',passport='TEST0003'))
    for _ in range(5):
        request('verify',body=dict(last,code=str((int(last['code'])+1)%1000000).zfill(6)),status=403)
    request('verify',body=last,status=403)
    assert call('GET','/__test/tick')['codes']==before_codes+3
    off=devices.pair(call,request,key)
    compare,revoked=devices.second_phone(call,start,who,request,key,params)
    base=org+'/journey/'+booking['sale']['groupID']
    revision=call('GET',base+'/clock',headers=phone)['revision']
    target=base+'/document/'+booking['sale']['id']+'/1/ticket'
    result=call('PUT',target,dict(name='Aziz Tester',verified=True,pages=[jpeg],expectedRevision=revision),phone)
    doc=dict(kind='ticket',version=result['revision'])
    assert request('document',key,doc)['pages']==1
    assert call('GET','/__test/tick')['documents']==0
    call('POST','/__test/due-docs',{})
    sent=call('GET','/__test/tick')
    assert sent['ok'] and sent['documents']==2 and sent['email']==sent['sms']==1,sent
    assert sent['whatsappDocs']==1 and sent['telegramDocs']==1,sent
    compare()
    latest=call('GET',path+'/connect',headers=phone)['documentChannels']
    assert {ch['channel'] for ch in latest}=={'email','sms','telegram','whatsapp'}
    assert all(ch['state']=='accepted' for ch in latest)
    off()
    call('PUT',target+'/revoke',dict(version=doc['version'],expectedRevision=doc['version']),phone)
    request('document',key,doc,404)
    assert request('status',key)['journey']['documents']==detail['documents']
    print("PASS ticket updates across SMS, email, WhatsApp and Telegram, revocation preserves voucher")
    def after_revoke():
        revoked()
        request('preview',status=410)
        request('status',key,status=401)
        request('document',key,params,401)
        print('PASS scheduled email/SMS, OTP, CAS, attempt limit, balance, scoped voucher, logout, QR revocation')
    return after_revoke
