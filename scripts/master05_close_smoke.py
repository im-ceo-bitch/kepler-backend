"""Master 05, compiled Worker and the last Master 03–04 family fixture."""
from uuid import uuid4


def exercise(call, org, desktop, phone, colleague, path, detail):
    sale = detail['sale']
    dep = sale['groupID']
    close = org + '/departure-close/' + dep
    plan = org + '/departures/' + dep

    def read(actor=desktop, status=200):
        return call('GET', close, headers=actor, status=status)

    def post(payload, actor=desktop, status=200):
        return call('POST', close, payload, actor, status=status)

    def command(report, action, **extra):
        return dict(id=str(uuid4()), action=action, revision=report['revision'],
                    stamp=report['stamp'], note='Test evidence', **extra)

    book = call('GET', plan, headers=desktop)
    d = book['departure']
    if d['mode'] != 'manual':
        assert read()['mode'] == d['mode']
        data = dict(expectedRevision=d['revision'], planRevision=d['planRevision'], mode='manual',
                    groups=book['groups'], tasks=[dict(t, route='manual') for t in book['tasks']],
                    budgetMinor=book['budgetMinor'], currency=book['currency'])
        call('PUT', plan, data, desktop)
    read(colleague, 403)
    initial = read()
    assert initial['phase'] == 'planned' and initial['revision'] == 0 and not initial['blockers']
    assert initial['isOwner'] and initial['people'] == initial['assigned'] == initial['verified'] == 3
    f = initial['financial']
    assert f['currency'] == 'USD' and f['paidMinor'] == 300000 and f['dueMinor'] == 150000
    assert f['debts'] == [dict(saleID=sale['id'], dueMinor=150000)]
    assert not f['issues'] and not f['review'] and not f['reconcile']
    dispute = command(initial, 'dispute', amountMinor=100, reference=sale['id'])
    post(dispute, colleague, 403)
    post(dict(dispute, amountMinor=0), status=422)
    post(dict(dispute, unrecognized=0), status=422)
    post(command(initial, 'close'), status=409)
    opened = post(dispute)
    assert opened['financial']['issues'][0]['id'] == dispute['id']
    assert opened['financial']['issues'][0]['saleID'] == sale['id']
    assert post(dispute, phone) == opened == read(phone)
    post(dict(dispute, note='Different evidence'), phone, 409)
    post(command(initial, 'gather'), status=409)
    cleared = post(command(opened, 'resolve', reference=dispute['id']), phone)
    assert not cleared['financial']['issues'] and cleared['financial']['paidMinor'] == 300000
    gathering = post(command(cleared, 'gather'))
    assert gathering['phase'] == 'gathering' and gathering['revision'] == 3
    assert {'DATE', 'TICKET', 'VISA', 'TASKS', 'ATTEND', 'SERVICES'} <= set(gathering['blockers'])
    post(command(gathering, 'depart'), status=409)
    post(command(gathering, 'return'), status=409)
    assert call('GET', path, headers=phone)['sale']['cashPaidMinor'] == 300000
    print('PASS manual lifecycle, scoped finance, issue resolution, two devices, replay and departure guards')
