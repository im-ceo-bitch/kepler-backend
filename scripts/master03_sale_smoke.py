"""Compiled Worker exercise. Synthetic identities, blank JPEG, no remote services."""
import base64
import zlib
from uuid import uuid4
import master03_portal_smoke

JPEG = base64.b64encode(zlib.decompress(base64.b64decode('eJz7f+P/AwYBLzdPNwZGRgYGRiBk+H+bwZmBg42NnY2Vg52dnZOTg4tHhJeHm5tHUkiYX0RWSl5OVkpGRkFFT11BSUdZRkbDXFPHwNDExERe3dLWwshGz9jECGQIIycnJw83jwQvr4SRooyiEcng/wEGQQ5GB8YHzIxKDEyCjMyCjP+PMMgD3cnKCAYMUMDIxMzCysbOwcnFDVSwVYCBiZGZmYmFmZWVhQUoWwuUZ2ARZBVSNHRkEw5MZFcqFDFqnLiQQ9lp40HRoIsfVIyTipo4ucTEJSSlVNXUNTS1TEzNzC0srZxdXN3cPTy9gkNCw8IjIqOSU1LT0jMys4pLSsvKKyqrmlta29o7OrsmTZ4yddr0GTNnLVq8ZOmy5StWrtq0ecvWbdt37Nx16PCRo8eOnzh56tLlK1evXb9x89bDR4+fPH32/MXLVx8/ff7y9dv3Hz9/gfzFyMDMCANY/SUI9BcTCwszCzvIX4xM5SAFgiysioZsQo6B7ImFwkpGjRwiThMXbjzIqWwc9EE0qegil5iKyUPVjyCvgX1GnMeayPIZ3GMIf91i4GFmBEYesyCDPcP3XxqLGrhG8SgexaN4FI/iUTyKRzHVsP3/mwCnC+tc'))).decode()

def exercise(call, org, desktop, phone, colleague, post):
    root = org + '/active-sales'
    def read(path, actor=desktop):
        return call('GET', path, headers=actor)
    group = read(org + '/departures')['items'][-1]['id']
    initial = next(i for i in read(root+'/inventory')['items'] if i['groupID']==group)
    # Occupy the first 47 seats with other pending parties, then sell the last three.
    holds=[]
    for count in (20,20,7):
        request = dict(id=str(uuid4()),groupID=group,groupRevision=initial['groupRevision'],party=count)
        holds.append(call('POST',root,request,colleague)['sale'])
    cmd = dict(id=str(uuid4()),groupID=group,groupRevision=initial['groupRevision'],party=3)
    created=call('POST',root,cmd,desktop)
    assert created['inventory']['available']==0
    assert call('POST',root,cmd,phone)['sale']['id']==created['sale']['id']
    path=root+'/'+cmd['id']
    rev=created['sale']['revision']
    assert read(path,phone)['sale']==created['sale']
    assert read(root,phone)['revision']==read(root+'/clock')['revision']
    call('GET',path,headers=colleague,status=404)
    contact=dict(name='Test Family',phone='+998901234567',backupPhone='+998901234568',email='family@example.invalid',channels=['sms','email','whatsapp'],notificationConsent=True)
    call('PUT',path+'/contact',dict(expectedRevision=rev,contact=dict(contact,backupPhone=contact['phone'])),phone,status=422)
    detail=call('PUT',path+'/contact',dict(expectedRevision=rev,contact=contact),phone)
    call('PUT',path+'/contact',dict(expectedRevision=rev,contact=contact),desktop,status=409)
    assert read(path)['contact']==contact
    before=read(root+'/clock')['revision']
    for slot,name in enumerate(['Aziz','Ilhom','Salim'],1):
        fields=dict(firstName=name,lastName='Tester',passport=f'TEST000{slot}',nationality='UZB',
                    sex='M',birth='1985-03-10',expiry='2036-02-18',verified=True)
        entry=path+'/travelers/'+str(slot)
        cmd=dict(expectedRevision=detail['sale']['revision'],fields=fields,consent=True)
        call('PUT',entry,dict(cmd,consent=False),phone,status=422)
        if slot==1:
            call('PUT',entry,dict(cmd,pages=[JPEG]),phone,status=422)
            cmd.update(pages=[JPEG],scanConsent=True,retentionDays=30)
        if slot==2:
            call('PUT',entry,dict(cmd,fields=dict(fields,passport='TEST0001')),phone,status=422)
        detail=call('PUT',entry,cmd,phone if slot!=2 else desktop)
        if slot==1:
            first=detail['travelers'][0]['pdfVersion']
            assert detail['travelers'][0]['scansExpireAt'] and first
            cmd.update(expectedRevision=detail['sale']['revision'])
            call('PUT',entry,dict(cmd,fields=dict(fields,firstName='Wrong')),phone,status=409)
            detail=call('PUT',entry,cmd,phone)
            assert len(read(entry+'/pdf-versions')['items'])==2
            assert base64.b64decode(read(entry+'/pdf/'+str(first))['pdf']).startswith(b'%PDF')
            call('GET',entry+'/pdf',headers=colleague,status=404)
        assert read(path+'/status')['sale']['revision']==detail['sale']['revision']
        if slot==2:
            assert not detail['travelers'][slot-1]['hasDocument']
        if slot!=1:
            cmd.update(expectedRevision=detail['sale']['revision'],pages=[JPEG],scanConsent=True,retentionDays=7)
            detail=call('PUT',entry,cmd,phone)
    assert all(t['pdfVersion'] for t in detail['travelers'])
    assert read(path)['travelers']==detail['travelers'] and all(t['verifiedAt'] for t in detail['travelers'])
    import master12_privacy_smoke
    master12_privacy_smoke.exercise(path, desktop, phone, colleague, detail['sale']['revision'])
    page=read(root+'/clients/0')
    assert len([i for i in page['items'] if i['saleID']==detail['sale']['id']])==3 and page['revision']>before
    assert not any('passport' in row or 'phone' in row for row in page['items'])
    assert not read(root+'/clients/0',colleague)['items']
    call('GET',root+'/clients/1/'+str(before),headers=desktop,status=409)
    call('PUT',path+'/reserve',dict(expectedRevision=detail['sale']['revision']),desktop,status=409)
    detail=master03_portal_smoke.verify(call,path,desktop,detail)
    detail=call('PUT',path+'/reserve',dict(expectedRevision=detail['sale']['revision']),desktop)
    assert detail['sale']['state']=='reserved'
    assert read(path,phone)['inventory']['available']==0
    for hold in holds:
        call('PUT',root+'/'+hold['id']+'/cancel',dict(expectedRevision=hold['revision']),colleague)
    assert read(path,phone)['inventory']['available']==47
    assert detail['sale']['totalMinor']==450000
    assert read(path+'/connect')['state']=='not_created'
    post(desktop,'collect',300000,saleID=detail['sale']['id'])
    call('GET',path+'/connect',headers=phone,status=409)
    detail=read(path,phone)
    assert detail['sale']['cashPaidMinor']==300000
    detail=master03_portal_smoke.verify_payment(call,path,phone,detail)
    import master04_ops_smoke
    detail=master04_ops_smoke.exercise(call,org,desktop,phone,colleague,path,detail)
    invite=call('POST',path+'/connect/finish',{},desktop)
    assert invite['cashDueMinor']==150000 and invite['state']=='issued'
    assert read(path+'/connect',phone)['inviteID']==invite['inviteID']
    import master04_customer_smoke
    after_revoke=master04_customer_smoke.exercise(call,invite,org,phone,path,detail,JPEG,desktop)
    revoked=call('POST',path+'/connect/revoke',dict(inviteID=invite['inviteID']),phone)
    after_revoke()
    assert revoked['state']=='revoked' and 'url' not in revoked
    assert read(path+'/connect')['state']=='revoked'
    detail=read(path)
    entry=path+'/travelers/1'
    cleared=call('PUT',entry+'/erase-scans',dict(expectedRevision=detail['sale']['revision']),desktop)
    assert not cleared['travelers'][0]['hasDocument'] and cleared['travelers'][0]['verifiedAt']
    assert not read(entry+'/pdf-versions',phone)['items']
    call('GET',entry+'/pdf/'+str(first),headers=phone,status=404)
    remaining=read(path,phone)
    assert remaining['sale']['cashPaidMinor']==300000
    assert [t['hasDocument'] for t in remaining['travelers']]==[False,True,True]
    assert remaining['portal']['canFinish']
    print('PASS two device sessions, 3 adults, contact, manual entry, consent, revisions, PDF, portal, cash, erasure')
    import master05_close_smoke
    master05_close_smoke.exercise(call,org,desktop,phone,colleague,path,remaining)
    import master05_return_smoke
    master05_return_smoke.exercise(call,org,desktop,phone,colleague,path,remaining)
