"""Independent staff sessions and guest proofs against local workerd only."""
from concurrent.futures import ThreadPoolExecutor
import hmac
import json
import re

PROVIDER = '/api/business/v1/notifications/'


def receipt(call, sequence, state):
    value = dict(metadata=dict(phone_number_id='991122334455'),
                 statuses=[dict(id='wamid.test'+str(sequence),status=state)])
    body = dict(object='whatsapp_business_account',entry=[dict(changes=[dict(field='messages',value=value)])])
    call('POST',PROVIDER+'whatsapp',body,status=403)
    sig = hmac.digest(b'test_only_meta_app_secret_0123456789',json.dumps(body).encode(),'sha256').hex()
    assert call('POST',PROVIDER+'whatsapp',body,{'X-Hub-Signature-256':'sha256='+sig})['ok']


def invitations(call, path, phone, desktop):
    def snapshot():
        return call('GET',path+'/connect',headers=phone)
    def row():
        return next(c for c in snapshot()['channels'] if c['channel']=='whatsapp')
    root, sale = path.rsplit('/',1)
    def attention():
        return next(s['deliveryAttention'] for s in call('GET',root,headers=desktop)['items'] if s['id']==sale)
    assert set(snapshot()['otpChannels'])=={'sms','email'}
    wa_only=call('GET',path+'/connect',headers={**phone,'x-test-only-wa':'1'})
    assert wa_only['ready'] and not wa_only['otpChannels']
    assert row()['state']=='accepted' and not attention()
    receipt(call,1,'failed')
    failed=row()
    assert failed['state']=='failed' and failed['retryable'] and attention()
    body=dict(inviteID=snapshot()['inviteID'],topic='invite',attempt=failed['attempt'])
    def retry(device):
        return call('POST',path+'/connect/retry/whatsapp',body,device,status=(200,409))
    with ThreadPoolExecutor(max_workers=2) as pool:
        results=list(pool.map(retry,[desktop,phone]))
    assert sum('channels' in r for r in results)==1
    assert row()['attempt']!=failed['attempt'] and row()['retries']==1 and not attention()
    tick=call('GET','/__test/tick')
    assert tick['ok'] and tick['whatsapp']==2
    receipt(call,1,'delivered')
    assert row()['state']=='accepted'
    receipt(call,2,'delivered')
    receipt(call,2,'failed')
    assert row()['state']=='delivered' and not row()['retryable']
    assert call('GET','/__test/tick')['whatsapp']==2
    print('PASS WhatsApp authenticated receipts, manager alert, two devices retry once, stale events ignored')


def pair(call, request, key):
    def preferences(action='status'):
        return request('notifications',key,dict(action=action))
    request('notifications',body={'action':'telegram'},status=401)
    first=preferences()
    assert first['telegramReady'] and not first['telegramPaired']
    url=preferences('telegram')['telegramURL']
    assert re.fullmatch(r'https://t\.me/iumrah_local_test_bot\?start=[a-zA-Z0-9_-]{43}',url)
    token=url.split('=')[1]
    def link(kind,auth=True):
        m={'from':dict(id=345678,is_bot=False),'chat':dict(type=kind,id=345678),'text':'/start '+token}
        headers={'X-Telegram-Bot-Api-Secret-Token':'test_only_telegram_webhook_secret_0123456789'} if auth else {}
        call('POST',PROVIDER+'telegram',dict(message=m),headers,status=200 if auth else 403)
    link('private',False)
    link('group')
    assert not preferences()['telegramPaired']
    link('private')
    link('private')
    assert preferences()['telegramPaired']
    tick=call('GET','/__test/tick')
    assert tick['ok'] and tick['telegram']==1,tick
    def off():
        assert not preferences('disconnect')['telegramPaired']
        link('private')
        assert not preferences()['telegramPaired']
        assert call('GET','/__test/tick')['telegram']==1
        print('PASS explicit Telegram consent, private chat, one-use link, disconnect and replay')
    return off


def second_phone(call, start, who, request, key, params):
    call('POST','/__test/advance-proof',{})
    second=request('verify',body=start(who))['access']
    assert key!=second
    def compare():
        a,b=[request('status',k) for k in [key,second]]
        for field in ('paidMinor','totalMinor','dueMinor','journey'):
            assert a[field]==b[field]
        assert request('document',second,params)['pdf']==request('document',key,params)['pdf']
    compare()
    def revoked():
        request('status',second,status=401)
        request('document',second,params,401)
        request('notifications',second,{'action':'status'},401)
        print('PASS second guest proof, matching payment, identical permitted PDF, both lose access')
    return compare,revoked
