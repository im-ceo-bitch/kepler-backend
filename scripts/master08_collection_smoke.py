"""Local Worker, D1 and synthetic remote transport only. No live merchant."""
from uuid import uuid4


def exercise(call, org, desktop, phone, other):
    def remote(mode):
        return call('POST', '/__test/pay08', {'mode': mode})
    remote('reset')
    sale = '00000000-0000-4000-8000-000000000071'
    path = org + '/collections/' + sale
    landing = '/api/business/v1/pay'
    def read():
        return call('GET', path, headers=phone)
    initial = read()
    assert initial['enabled'] and initial['sandbox'] and initial['allowed'] == ['create']
    assert (initial['totalMinor'],initial['paidMinor'],initial['dueMinor']) == (450000,300000,150000)
    call('GET',path,headers=other,status=403)
    def send(action, status=None, **args):
        rev = read()['revision']
        cmd = dict(id=str(uuid4()), revision=rev, action=action, **args)
        r = call('POST', path, cmd, desktop)
        again = call('POST', path, cmd, phone)
        assert again['revision']==r['revision'] and again['paidMinor']==r['paidMinor']
        if status:
            assert r['item']['status']==status, (action,status,r['item']['status'],r.get('issue'),remote('inspect'))
        return r
    cmd = dict(id=str(uuid4()), revision=0,action='create', amountMinor=150001)
    call('POST',path,cmd,desktop,status=409)
    call('POST',path,dict(cmd,status='settled'),desktop,status=422)
    row = send('create','open',amountMinor=150000)
    url = row['item']['url']
    assert url.startswith('https://iumrah-backend.helloiumrah.workers.dev'+landing+'#')
    link,token=url.split('#')[1].split('.')
    assert len(token)==43 and row['item']['id']==link
    check = dict(id=link,token=token,action='check')
    call('POST',landing,dict(check,token='0'*43),status=404)
    call('POST',landing,dict(check,amountMinor=49),status=404)
    call('POST',landing,check,{'Origin':'https://other.invalid'},status=403)
    public = call('POST',landing,check)
    assert set(public)=={'ok','amountMinor','currency','status','sandbox','allowStart'}
    assert public['amountMinor']==150000 and public['allowStart']
    for _ in range(2):
        x=call('POST',landing,dict(check,action='start'))
        assert x['status']=='review' and not x['allowStart']
    assert remote('inspect')['counts']['authorize']==1,remote('inspect')
    assert not read()['item']['url']
    remote('unknown')
    r=send('refresh','review')
    assert r['paidMinor']==300000 and r['allowed']==['refresh']
    remote('authorized')
    r=send('refresh','review')
    assert 'capture' in r['allowed'],r.get('issue')
    send('capture','review')
    mismatch=remote('mismatch')
    r=send('refresh','captured')
    assert r['paidMinor']==300000 and 'reconcile' in r['allowed']
    r=send('reconcile','captured',statementID=mismatch['statementID'])
    assert r['issue']=='STATEMENT_MISMATCH' and r['paidMinor']==300000
    captured=remote('captured')
    r=send('reconcile','settled',statementID=captured['statementID'])
    assert r['paidMinor']==450000 and r['dueMinor']==0
    assert send('refresh','settled')['paidMinor']==450000
    print('PASS Master 08 mixed USD 3000 + 1500, single authorization, unknown response, statement mismatch and repeated notification')
    remote('dispute')
    send('refresh','dispute')
    debit=remote('reversed')
    send('refresh','dispute')
    r=send('reconcile','reversed',statementID=debit['statementID'])
    assert r['paidMinor']==449000
    won=remote('recovered')
    send('refresh','dispute')
    assert send('reconcile','settled',statementID=won['statementID'])['dueMinor']==0
    remote('refundPending')
    send('refresh','refundPending')
    refund=remote('refunded')
    send('refresh','refundPending')
    r=send('reconcile','refunded',statementID=refund['statementID'])
    assert r['paidMinor']==449500 and r['item']['refundedMinor']==1500
    assert r['reductionMinor']==500 and r['dueMinor']==0
    sale_status=call('GET',org+'/active-sales/'+sale+'/status',headers=phone)['sale']
    assert (sale_status['cashPaidMinor'],sale_status['cashDueMinor'],sale_status['reductionMinor'])==(449500,0,500)
    assert send('refresh','refunded')['paidMinor']==449500
    counts=remote('inspect')['counts']
    assert counts['invalid']==0 and all(counts[k]==1 for k in ('receipt','attempt','plan','checkout','authorize','route','capture','funding')),counts
    print('PASS Master 08 dispute, debit, recovery and refund. Every remote mutation accepted exactly once')
