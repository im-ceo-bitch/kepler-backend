"""Exercise the production handlers via an isolated local Worker and synthetic companies."""
from concurrent.futures import ThreadPoolExecutor
from threading import Barrier
from uuid import uuid4


def key():
    return str(uuid4())


def exercise(call, org, a, b, agency, supplier, third, thread, saved):
    path = org + '/supply'
    vendor = supplier.path.removesuffix('/suppliers') + '/supply'
    outside = third.path.removesuffix('/suppliers') + '/supply'
    plan = call('GET', saved[0], headers=a)
    departure = plan['departure']
    day = departure['startDay']
    first, second = (x['id'] for x in plan['groups'][:2])
    call('GET', path, headers=b, status=403)
    assert not call('GET', path, headers=a)['items']
    assert call('GET', vendor, headers=b)['verified']
    stock = dict(id=key(), revision=0, component='hotel', code='MKK-DOUBLE', title='Мекка · Двухместный',
                 unit='room_night', currency='USD', capacity=25, tariffMinor=18500,
                 startDay=day, endDay=day+12, releaseDays=3, paymentDays=7, cancelDays=4,
                 depositBps=2500, holdMinutes=30, published=True, archived=False,
                 exceptions=[dict(startDay=day+1, endDay=day+1, capacity=22, tariffMinor=19999),
                             dict(startDay=day+6, endDay=day+7, capacity=0, tariffMinor=21000)])

    def publish(body, status=200):
        result = call('POST', vendor+'/catalog', body, b, status=status)
        if status == 200:
            value = result['stock']
            assert value['supplier'] == supplier.org and value['revision'] == body['revision']+1
            return value

    def preview(spec, status=200):
        result = call('POST', path+'/preview', spec, a, status=status)
        if status == 200:
            return result['quote']

    def create(spec, action, **details):
        return dict(id=key(), spec=spec, action=action, token=preview(spec)['token'], **details)

    def post(cmd, status=200):
        result = call('POST', path, cmd, a, status=status)
        if status == 200:
            assert result['order']['id'] == cmd['id']
            return result['order']

    def change(order, side, action, status=200, **params):
        base, actor = (path, a) if side == 'buyer' else (vendor, b)
        cmd = dict(id=key(), revision=order['revision'], action=action, **params)
        url = base+'/'+order['id']
        result = call('POST', url, cmd, actor, status=status)
        if status == 200:
            current = result['order']
            assert current['revision'] == order['revision']+1
            assert current['events'][-1]['action'] == action
            assert call('POST', url, cmd, actor)['order'] == current
            return current

    def calendar():
        page = call('GET', vendor+'/calendar/'+stock['id'], headers=b)
        assert page['org'] == supplier.org and len(page['days']) == 13
        return page['days']

    listed = publish(stock)
    call('GET', path+'/calendar/'+stock['id'], headers=a, status=404)
    call('GET', outside+'/calendar/'+stock['id'], headers=b, status=404)
    assert calendar()[1] == dict(day=day+1,capacity=22,held=0,committed=0,available=22,tariffMinor=19999)
    assert calendar()[6]['available']==0
    assert publish(stock) == listed
    publish(dict(stock, capacity=40), 409)
    publish(dict(stock, id=key()), 409)
    publish(dict(stock, id=key(), code='BAD', exceptions=stock['exceptions']*2), 422)
    assert listed in call('GET', path+'/catalog', headers=a)['items']
    assert call('GET', vendor+'/catalog/0', headers=b)['items'][0] == listed
    spec = dict(departure=departure['id'], groupID=first, component='hotel', source='catalog',
                startDay=day, endDay=day+2, quantity=25, listingID=listed['id'], listingRevision=1)
    preview(dict(spec, groupID=key()), 409)
    preview(dict(spec, quantity=0), 422)
    preview(dict(spec, endDay=departure['endDay']), 409)
    quote = preview(spec)
    assert not quote['canHold'] and quote['canRequest']
    assert [x['deficit'] for x in quote['days']] == [0,3,0]
    assert quote['totalMinor'] == 25*(18500*2+19999)
    assert quote['depositMinor'] == (quote['totalMinor'] + 3)//4
    assert quote['releaseAt'] == (day-2)*86400-10800
    assert not preview(dict(spec,startDay=day+6,endDay=day+7,quantity=1))['canHold']
    post(create(spec, 'hold'),409)
    allowed = create(dict(spec,quantity=1),'hold')
    assert call('POST','/__test/pilot',dict(revoked=True),a)['ok']
    assert call('POST',path,allowed,a,status=409)['error']=='SUPPLY_PILOT_REQUIRED'
    assert call('POST','/__test/pilot',dict(revoked=False),a)['ok']
    once = post(allowed)
    assert call('POST','/__test/pilot',dict(revoked=True),a)['ok']
    assert post(allowed)==once
    change(once,'buyer','submit',409)
    assert change(once,'buyer','cancel')['status']=='cancelled'
    assert call('POST','/__test/pilot',dict(revoked=False),a)['ok']
    print('PASS exact supplier gate, receipt replay, exit on withdrawal')
    # Two different groups, a public offer and a negotiated agreement spend
    # the same physical room type. Exactly one request can own the final room.
    one = dict(spec, quantity=22)
    two = dict(one, groupID=second, source='contract', contractID=thread, contractRevision=3)
    assert preview(two)['totalMinor'] == 22*3*17000
    gate = Barrier(2)
    prepared = [create(x, 'hold') for x in (one, two)]

    def reserve(command):
        gate.wait(timeout=10)
        return call('POST', path, command, a, status=(200,409))

    with ThreadPoolExecutor(max_workers=2) as pool:
        results = list(pool.map(reserve, prepared))
    assert sum(r['ok'] for r in results) == 1
    index = next(i for i,r in enumerate(results) if r['ok'])
    held = results[index]['order']
    assert held['status'] == 'held' and post(prepared[index]) == held
    assert preview(one)['days'][1]['available'] == 0
    limits=calendar()[1]
    assert (limits['held'],limits['committed'],limits['available'])==(22,0,0)
    post(dict(prepared[index],note='different'),409)
    call('GET', outside+'/'+held['id'], headers=b, status=404)
    assert not call('GET', outside, headers=b)['items']
    change(held,'seller','submit',409)
    publish(dict(stock,revision=1,exceptions=[],capacity=15),409)
    submitted = change(held,'buyer','submit')
    assert submitted['status']=='pending' and submitted['expires']==held['expires']
    change(submitted,'buyer','confirm',409,reference='self')
    change(submitted,'seller','confirm',422)
    booked = change(submitted,'seller','confirm',reference='HTL-001')
    assert booked['status']=='confirmed' and booked['expires'] is None
    undo = change(booked,'buyer','cancel')
    assert undo['status']=='cancelPending' and preview(one)['days'][1]['available']==0
    limits=calendar()[1]
    assert (limits['held'],limits['committed'],limits['available'])==(0,22,0)
    kept = change(undo,'seller','refuseCancel',reference='Check holder')
    assert kept['status']=='confirmed' and kept['reference']=='HTL-001'
    undo = change(kept,'buyer','cancel')
    void = change(undo,'seller','approveCancel',reference='HTL-001-C')
    assert void['status']=='cancelled' and preview(one)['days'][1]['available']==22
    assert call('GET',path+'/'+held['id'],headers=a)['order']==void
    print('PASS shared physical quota, 22 of 25, one concurrent hold, bilateral confirmation and cancellation')

    rfq = post(create(spec,'request',note='Нужны три дополнительных номера'))
    assert rfq['status']=='requested' and preview(one)['days'][1]['available']==22
    change(rfq,'seller','quote',409,tariffMinor=19100)
    second_edition = dict(stock,revision=1,exceptions=[],capacity=30,tariffMinor=22000)
    publish(second_edition)
    preview(spec,409)
    quoted = change(rfq,'seller','quote',tariffMinor=19100)
    assert quoted['status']=='quoted' and quoted['quote']['totalMinor']==25*3*19100
    assert quoted['spec']['listingRevision']==2
    updated = dict(one,listingRevision=2)
    assert preview(updated)['days'][1]['available']==5
    sent=change(quoted,'buyer','submit')
    change(sent,'seller','reject',reference='Release requested')
    assert preview(updated)['days'][1]['available']==30
    hidden = dict(second_edition,revision=2,published=False,contractIDs=[thread])
    publish(dict(hidden,contractIDs=[key()]),409)
    publish(dict(hidden,contractIDs=[thread,thread]),422)
    deluxe = publish(dict(stock,id=key(),code='MKK-DELUXE',title='Deluxe',contractIDs=[]))
    preview(dict(two,listingID=deluxe['id']),409)
    assert preview(dict(one,listingID=deluxe['id']))['canHold']
    publish(hidden)
    filtered=call('GET', path+'/catalog', headers=a)['items']
    assert next(x for x in filtered if x['id']==stock['id'])['contractIDs']==[thread]
    assert not call('GET',path+'/catalog/1',headers=a)['items']
    fresh = dict(two,listingRevision=3)
    assert preview(fresh)['canHold']
    preview(dict(one,listingRevision=3),409)
    stale = create(fresh,'hold')
    post(dict(stale,spec=dict(fresh,quantity=21)),409)
    contract_order=post(stale)
    assert contract_order['quote']['totalMinor']==3*22*17000
    change(contract_order,'buyer','cancel')
    private = next(c for c in plan['contracts'] if not c.get('supplierOrg') and c['number']=='FARE-1')
    private_spec=dict(departure=departure['id'],groupID=second,source='contract',component='flight',
                      quantity=1,startDay=day,endDay=day,contractID=private['id'],contractRevision=private['revision'])
    private_order=post(create(private_spec,'record',reference='EXT-2'))
    assert private_order['quote']['totalMinor']==private['tariffMinor']
    change(private_order,'buyer','cancel',reference='VOID-2')
    manual=dict(departure=departure['id'],groupID=second,source='manual',component='transfer',
                quantity=1,startDay=day,endDay=day,manualName='Local bus',manualUnit='group',
                manualCurrency='SAR',manualTariffMinor=32000)
    post(create(manual,'record'),422)
    receipt=post(create(manual,'record',reference='BUS-01'))
    assert receipt['status']=='recorded' and receipt['supplier'] is None
    call('GET',vendor+'/'+receipt['id'],headers=b,status=404)
    change(receipt,'buyer','cancel',reference='BUS-VOID')
    flight=dict(stock,id=key(),code='HY335',component='flight',unit='person',title='HY335 TAS-JED',
                capacity=50,exceptions=[],startDay=day,endDay=day,releaseDays=120)
    flight=publish(flight)
    ticket=dict(spec,listingID=flight['id'],component='flight',quantity=50,endDay=day)
    preview(dict(ticket,endDay=day+1),422)
    estimate=preview(ticket)
    assert not estimate['canHold'] and estimate['canRequest']
    req=post(create(ticket,'request'))
    quoted=change(req,'seller','quote',tariffMinor=63000)
    assert quoted['quote']['totalMinor']==3150000
    change(quoted,'buyer','cancel')
    assert call('GET',path+'/page/0',headers=a)['items']
    print('PASS negotiated supplement, revised inventory, manual reference, private catalog, late flight request')
