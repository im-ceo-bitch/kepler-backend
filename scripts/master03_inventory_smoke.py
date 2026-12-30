"""Run on the local compiled Worker after the Master 02 fixture, with synthetic actors."""
from concurrent.futures import ThreadPoolExecutor
from threading import Barrier
from uuid import uuid4


def exercise(call, org, a, b):
    path = org + '/active-sales'
    group = call('GET', org + '/departures', headers=a)['items'][-1]['id']

    def inventory(user):
        items = call('GET', path + '/inventory', headers=user)['items']
        return next(i for i in items if i['groupID'] == group)

    initial = inventory(a)
    assert initial['available'] == 50 and initial['open'] and initial['current']
    held = []

    def request(size):
        return dict(id=str(uuid4()), groupID=group, groupRevision=initial['groupRevision'], party=size)

    for party in (20, 20, 9):
        body = request(party)
        created = call('POST', path, body, a)
        detail = created['inventory']
        assert 0 < detail['expiresAt'] - detail['now'] <= 900
        assert call('POST', path, body, a)['sale'] == created['sale']
        held.append((a, created['sale']))

    assert inventory(b)['available'] == 1 and inventory(b)['expiresAt'] is None
    gate = Barrier(2)

    def buy_last(user):
        body = request(1)
        gate.wait(timeout=10)
        response = call('POST', path, body, user, status=(200, 409))
        return user, body, response

    with ThreadPoolExecutor(max_workers=2) as pool:
        outcomes = list(pool.map(buy_last, [a, b]))
    assert sum(int(result['ok']) for _, _, result in outcomes) == 1
    winner, command, saved = next(row for row in outcomes if row[2]['ok'])
    loser, rejected, _ = next(row for row in outcomes if not row[2]['ok'])
    call('GET', path + '/' + rejected['id'], headers=loser, status=404)
    assert saved['inventory']['available'] == 0 and inventory(a)['held'] == 50
    renew = path + '/' + command['id'] + '/hold'
    check = dict(expectedRevision=saved['sale']['revision'])
    call('PUT', renew, check, loser, status=404)
    updated = call('PUT', renew, check, winner)
    assert updated['sale']['revision'] == check['expectedRevision'] + 1
    assert updated['inventory']['held'] == 50
    call('PUT', renew, check, winner, status=409)
    held.append((winner, updated['sale']))
    for user, sale in held:
        response = call('PUT', path + '/' + sale['id'] + '/cancel', dict(expectedRevision=sale['revision']), user)
        assert response['sale']['state'] == 'cancelled'
    assert inventory(b)['available'] == 50
    print('PASS inventory: concurrent last seat, no orphan, private hold, renewal, cancellation')
