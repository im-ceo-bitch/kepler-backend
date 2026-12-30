"""One package, two departures, two employee sessions, no remote providers."""
import time
import uuid


def exercise(call, org, a, b):
    def ident():
        return str(uuid.uuid4())

    def put(kind, model):
        path = org + '/planning/' + kind + '/' + model['id']
        return call('PUT', path, dict(plan=model, expectedRevision=model['revision']), a)['plan']

    now = int(time.time()) - 978307200
    product = put('product', dict(
        id=ident().upper(), revision=0, updatedAt=now, archived=False, name='Comfort',
        category='Comfort', source='mixed', origin='Tashkent', makkahNights=9, madinahNights=4,
        flightPlan='Group flight', makkahHotelPlan='Makkah', madinahHotelPlan='Madinah',
        transportPlan='Bus', visaPlan='Visa', guidePlan='Meeting', inclusions='Guide',
        mealPlan='Breakfast', conditions='Contract', currency='USD', targetPrice='1500'))
    path = org + '/departures'
    room = dict(single=0, twin=25, triple=0, quad=0)

    def departure(days):
        return put('departure', dict(
            id=ident().upper(), revision=0, updatedAt=now, archived=False, product=product,
            name='Comfort ' + str(days), startDate=now + 86400 * days, endDate=now + 86400 * (days+14),
            salesDeadline=now + 86400 * (days-10), minimum=10, maximum=50, targetPrice='1500',
            flightResource='Flight', hotelResource='Rooms', transferResource='Bus', visaResource='Visa',
            guideResource='Guide', responsibleRole='Operator', directSales=True,
            capacityPlan=dict(makkah=room, madinah=room, vehicles=[dict(id=ident(),count=1,seats=50)],
                              flightSeats=50, returnSeats=50)))

    feb, mar = departure(60), departure(90)
    first = path + '/' + feb['id']
    second = path + '/' + mar['id']
    listing = call('GET', path, headers=a)
    assert listing['canManage'] and len(listing['items']) == 2
    assert not call('GET', path, headers=b)['items']
    initial = call('GET', first, headers=a)
    assert initial['departure']['hasMeals'] and initial['departure']['makkahNights'] == 9
    assert initial['budgetMinor'] == initial['departure']['revision'] == 0
    assert initial['groups'] == initial['tasks'] == []
    owner = next(x for x in initial['members'] if x['role'] == 'owner')
    employee = next(x for x in initial['members'] if x['role'] == 'operator')

    def command(day, amount, member):
        groups = [dict(id=ident(), name=name, seats=25) for name in ['One', 'Two']]
        def task(who, part, route, group):
            return dict(id=ident(), title=part, route=route, component=part, dueDay=day-7,
                        serviceDay=day, status='todo', assigneeID=who['id'], memberToken=who['token'],
                        groupID=group['id'], assignmentValid=True)
        return dict(expectedRevision=0, planRevision=1, mode='hybrid', budgetMinor=amount, currency='USD',
                    groups=groups, tasks=[task(member, 'flight', 'manual', groups[0]),
                                           task(owner, 'hotel', 'iumrah', groups[1])])

    one = command(initial['departure']['startDay'], 750000, employee)
    two = command(call('GET', second, headers=a)['departure']['startDay'], 900000, owner)
    call('PUT', first, dict(one, mode='manual'), a, status=422)
    saved = call('PUT', first, one, a)
    call('PUT', first, one, a, status=409)
    call('PUT', second, two, a)
    two['groups'][0]['seats'], two['groups'][1]['seats'] = 30, 20
    changed = call('PUT', second, dict(two, expectedRevision=1, budgetMinor=880000), a)
    assert changed['groups'] == two['groups'] and changed['budgetMinor'] == 880000
    assert saved == call('GET', first, headers=a)
    assert call('GET', path, headers=b)['items'] == [
        dict(saved['departure'], totalTasks=1)]
    call('GET', second, headers=b, status=404)
    view = call('GET', first, headers=b)
    assert not view['canManage'] and len(view['tasks']) == 1 and not view['members'] and not view['contracts']
    assert view['groups'] == one['groups'][:1] and 'budgetMinor' not in view
    assert 'memberToken' not in view['tasks'][0] and view['tasks'][0]['assigneeID'] == employee['id']
    call('PUT', first, dict(one, expectedRevision=1), b, status=403)
    update = dict(expectedRevision=1, planRevision=1, status='done')
    statuses = first + '/tasks/'
    call('PUT', statuses + one['tasks'][1]['id'], update, b, status=404)
    mine = statuses + one['tasks'][0]['id']
    call('PUT', mine, dict(update, budgetMinor=1), b, status=422)
    done = call('PUT', mine, update, b)
    assert done['departure']['revision'] == 2 and done['departure']['doneTasks'] == 1
    call('PUT', mine, update, b, status=409)
    assert call('GET', first, headers=a)['tasks'][0]['status'] == 'done'
    put('departure', dict(feb, name='Comfort updated'))
    assert call('GET', first, headers=a)['departure']['stale']
    assert not call('GET', path, headers=b)['items']
    call('PUT', first, dict(one, expectedRevision=2), a, status=409)
    one['tasks'][0]['status'] = 'done'
    reconciled = call('PUT', first, dict(one, expectedRevision=2, planRevision=2), a)
    assert not reconciled['departure']['stale'] and reconciled['departure']['doneTasks'] == 1
    assert call('GET', second, headers=a) == changed
    print('PASS departure operations: independent dates, budget, private groups, assignments, revisions')

    # Bind negotiated prices, then change the live contract. A client can send
    # stale or fabricated money but it cannot replace the server's snapshot.
    from master02_partners_smoke import fixture_pdf
    supplier = org + '/partners/' + ident()
    cid = ident()
    contract = supplier + '/contracts/' + cid
    day = initial['departure']['startDay']
    airline = dict(name='Demo Airways', contact='Groups', kind='flight', revision=0, archived=False)
    rate = dict(number='FARE-1', revision=0, partnerRevision=1, kind='price', startDay=day,
                endDay=day+90, paymentDays=2, releaseDays=0, quota=0, tariffMinor=24000,
                currency='USD', unit='person', archived=False)
    assert call('PUT', supplier, airline, a)['revision'] == 1
    assert call('PUT', contract, dict(rate, pdf=fixture_pdf()), a)['revision'] == 1
    live = next(c for c in call('GET', first, headers=a)['contracts'] if c['id'] == cid)
    one['tasks'][0].update(contractID=cid, contractRevision=1, partnerRevision=1,
                           tariff=dict(live, tariffMinor=1))
    bound = call('PUT', first, dict(one, expectedRevision=3, planRevision=2), a)
    assert bound['tasks'][0]['tariff'] == live and live['tariffMinor'] == 24000
    private = call('GET', first, headers=b)
    assert not private['contracts'] and 'tariff' not in private['tasks'][0]
    assert 'contractID' not in private['tasks'][0]
    assert call('PUT', contract, dict(rate, revision=1, tariffMinor=27500), a)['revision'] == 2
    kept = call('PUT', first, dict(one, expectedRevision=4, planRevision=2), a)
    assert kept['tasks'][0]['tariff'] == live
    current = next(c for c in kept['contracts'] if c['id'] == cid)
    assert current['revision'] == 2 and current['tariffMinor'] == 27500
    two['tasks'][0].update(contractID=cid, contractRevision=1, partnerRevision=1, tariff=live)
    call('PUT', second, dict(two, expectedRevision=2), a, status=409)
    two['tasks'][0]['contractRevision'] = 2
    renewed = call('PUT', second, dict(two, expectedRevision=2), a)
    assert renewed['tasks'][0]['tariff'] == current
    assert call('GET', first, headers=a) == kept
    print('PASS negotiated contract: private immutable price, updated terms on new date')


def rejoin(call, org, a, b):
    # The original membership has already been revoked by the host fixture.
    path = org + '/departures'
    call('GET', path, headers=b, status=403)
    offer = call('POST', org + '/invites', dict(role='operator'), a)
    receipt = call('POST', '/api/business/v1/accept', dict(token=offer['invitationToken']), b)['items'][0]
    assert receipt['role'] == 'operator' and not call('GET', path, headers=b)['items']
    feb = call('GET', path, headers=a)['items'][0]
    detail = path + '/' + feb['id']
    call('GET', detail, headers=b, status=404)
    old = call('GET', detail, headers=a)
    task = old['tasks'][0]
    assert task['assignmentValid'] is False
    operator = next(m for m in old['members'] if m['role'] == 'operator')
    assert task['assigneeID'] == operator['id'] and task['memberToken'] != operator['token']
    data = dict(expectedRevision=feb['revision'], planRevision=feb['planRevision'],
                mode=feb['mode'], groups=old['groups'], tasks=old['tasks'],
                currency=old['currency'], budgetMinor=old['budgetMinor'])
    call('PUT', detail, data, a, status=409)
    task.update(memberToken=operator['token'], assignmentValid=True, status='todo')
    call('PUT', detail, data, a)
    assert len(call('GET', detail, headers=b)['tasks']) == 1
    call('POST', org + '/team/' + offer['items'][0]['id'] + '/revoke', dict(version=receipt['version']), a)
    call('GET', detail, headers=b, status=403)
    print('PASS revoked assignments remain hidden until explicitly assigned again')
