"""Local compiled Worker only. Requires the isolated test runtime's departure clock."""
from uuid import uuid4


def exercise(call, org, desktop, phone, colleague, path, detail):
    from master03_sale_smoke import JPEG
    from master03_portal_smoke import verify_payment

    sale = detail['sale']
    dep = sale['groupID']
    sid = sale['id']
    close = org + '/departure-close/' + dep
    plan = org + '/departures/' + dep
    journey = org + '/journey/' + dep
    finance = org + '/finance'

    def get(url, actor=desktop):
        return call('GET', url, headers=actor)

    def action(report, name, status=200, actor=desktop):
        body = dict(id=str(uuid4()), revision=report['revision'], stamp=report['stamp'],
                    action=name, note='Synthetic ' + name + ' evidence')
        return call('POST', close, body, actor, status=status)

    def entry(kind, amount, status=200, **extra):
        revision = get(finance + '/revision')['revision']
        body = dict(id=str(uuid4()), revision=revision, kind=kind, amountMinor=amount,
                    note='Test evidence', **extra)
        return call('POST', finance + '/entries', body, desktop, status=status)

    def count():
        cash = get(finance)['shift']['expectedMinor']
        entry('count', cash, counts={'USD': cash})

    book = get(plan)
    date = book['departure']
    one = book['groups'][0]['id']
    owner = next(m for m in book['members'] if m['role'] == 'owner')
    guide = next(t for t in book['tasks'] if t['component']=='guide' and t['groupID']==one)
    tasks = [dict(guide, status='done')]
    for kind in ['flight', 'hotel', 'visa', 'transfer', 'meal', 'ziyarat', 'cash']:
        tasks.append(dict(id=str(uuid4()), route='manual', component=kind, title=kind,
                          dueDay=date['startDay']-1, serviceDay=date['startDay'], status='done',
                          assigneeID=owner['id'], memberToken=owner['token'], assignmentValid=True))
    updated = dict(expectedRevision=date['revision'], planRevision=date['planRevision'],
                   groups=book['groups'], tasks=tasks, currency=book['currency'],
                   budgetMinor=book['budgetMinor'], mode='manual')
    call('PUT', plan, updated, desktop)
    revision = get(journey+'/clock')['revision']

    def edit(part, **params):
        nonlocal revision
        body = dict(expectedRevision=revision, **params)
        revision = call('PUT', journey+part, body, phone)['revision']

    edit('/person/'+sid+'/3', makkahHotel='Hotel One', makkahRoom='102',
         madinahHotel='Hotel Two', madinahRoom='302', groupID=one, sharePhone=False)
    for slot, name in enumerate(['Aziz', 'Ilhom', 'Salim'], 1):
        edit(f'/check/{sid}/{slot}', attendance='present', issue='')
        for kind in ('voucher', 'ticket', 'visa'):
            if slot==1 and kind=='voucher':
                continue
            edit(f'/document/{sid}/{slot}/{kind}', name=name+' Tester', verified=True, pages=[JPEG])
    report = get(close)
    assert report['phase']=='gathering' and report['blockers']==['DATE'], report['blockers']
    call('POST', '/__test/departure-clock', dict(day=report['endDay']))
    report = get(close)
    assert not report['blockers'], report['blockers']
    away = action(report, 'depart')
    assert away['phase']=='departed'
    cost = 120000
    invoice = entry('invoice',cost,groupID=dep)['id']
    back = action(get(close), 'return', actor=phone)
    assert back['phase']=='returned' and {'DEBT','INVOICE','UNCOUNTED'} <= set(back['blockers'])
    assert back['financial']['invoices'][0]['id']==invoice
    assert back['financial']['profitMinor']==300000-cost
    call('GET',journey+'/guide/page/0',headers=colleague,status=403)
    call('GET',journey+'/guide/clock',headers=colleague,status=403)
    assert get(journey+'/clock')['phase']=='returned' and get(journey+'/page/0')['phase']=='returned'
    assert get(plan)['departure']['modeLocked'] and get(plan)['departure']['phase']=='returned'
    assert not next(i for i in get(org+'/active-sales/inventory')['items'] if i['groupID']==dep)['open']
    action(back, 'close', status=409)
    entry('collect',150000,saleID=sid)
    assert 'REVIEW' in get(close)['blockers']
    verify_payment(call, path, phone, get(path,phone))
    count()
    report = get(close)
    assert report['blockers']==['INVOICE'], report['blockers']
    action(report,'close',status=409)
    entry('settle',cost,source=owner['id'],reference=invoice)
    report = get(close)
    assert report['blockers']==['UNCOUNTED'], report['blockers']
    count()
    cleared = get(close,phone)
    assert not cleared['blockers'] and cleared['financial']['profitMinor']==450000-cost
    locked = action(cleared,'close')
    assert locked['phase']=='closed' and locked['history'][0]['profitMinor']==450000-cost
    entry('expense',5000,status=409,source=owner['id'],groupID=dep)
    assert get(close)['financial']['expenseMinor']==cost
    assert next(s for s in get(finance)['sales'] if s['id']==sid)['phase']=='closed'
    assert next(g for g in get(finance)['groups'] if g['id']==dep)['phase']=='closed'
    unlocked = action(get(close), 'reopen', actor=phone)
    assert unlocked['phase']=='returned'
    entry('expense',5000,source=owner['id'],groupID=dep)
    count()
    revised = action(get(close), 'close')
    history = revised['history']
    assert [e['action'] for e in history[:3]]==['close','reopen','close']
    assert history[2]==locked['history'][0] and history[0]['profitMinor']==450000-cost-5000
    call('POST', '/__test/departure-clock', dict(day=None))
    print('PASS compiled departure, return, outstanding invoice, debt, portal, recount, close, freeze and audited correction')
