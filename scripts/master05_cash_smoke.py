"""Mixed tender, counts, obligations and retry receipts in the compiled local Worker."""
from uuid import uuid4


def exercise(call, org, desktop, phone, colleague, sale):
    finance = org + '/finance'

    def read(actor=desktop):
        return call('GET', finance, headers=actor)

    def command(kind, amount=0, **fields):
        return dict(revision=read()['revision'], id=str(uuid4()), kind=kind,
                    amountMinor=amount, **dict({'note': ''}, **fields))

    def send(c, actor=desktop, status=200):
        return call('POST', finance + '/entries', c, actor, status=status)

    prior = read()
    opening = prior['totals']['cashMinor']
    assert prior['totals']['bankMinor'] == 0 and prior['shift']['expectedMinor'] == opening
    mixed = command('collect', 5000, note='Synthetic statement', saleID=sale, currency='UZS',
                    nativeMinor=62500000, rateMicros=12500000000,
                    bankReference='Test.777', bankPartMinor=10000)
    send(dict(mixed, bankPartMinor=10001), status=409)
    send(mixed, colleague, 409)
    assert read()['revision'] == prior['revision']
    result = send(mixed)
    assert send(mixed, phone) == result
    f = read(phone)
    assert f['revision'] == prior['revision']+2
    assert all(x['splitID'] == mixed['id'] for x in f['entries'][:2])
    assert f['totals']['cashMinor'] == opening+5000 and f['totals']['bankMinor'] == 10000
    assert f['totals']['dueMinor'] == prior['totals']['dueMinor']-15000
    send(command('deposit',1,bankReference='test.777'), status=409)
    send(command('deposit',opening+1,bankReference='Test.new'), status=409)
    send(command('count',opening+5000,counts={'USD':opening,'UZS':62499999}), status=409)
    send(command('count',opening+5000,counts={'USD':opening,'UZS':62499999},note='One missing'))
    assert not next(x for x in read()['checks'] if x['account']==f['uid'])['balanced']
    send(command('count',opening+5000,counts={'USD':opening,'UZS':62500000}),phone)
    deposit = command('deposit',1000,bankReference='Deposit-1',currency='UZS',nativeMinor=12500000)
    send(deposit)
    updated=read()
    assert updated['totals']['bankMinor']==11000 and updated['shift']['outgoingMinor']==1000
    send(command('bankCheck',11000,note='Statement 2',counts={'USD':10000,'UZS':12500000}))
    final=read(phone)
    assert final['shift']==updated['shift'] and final['entries'][0]['kind']=='bankCheck'
    assert next(x for x in final['checks'] if x['account']=='bank')['balanced']
    assert next(x for x in final['checks'] if x['account']==f['uid'])['dirty']
    assert not any(x.get('bankReference') or x['kind']=='bankCheck' for x in read(colleague)['entries'])
    assert send(mixed) == result
    print('PASS atomic UZS/USD payment, cross-device retry, reserved cash, bank and shift reconciliation')
