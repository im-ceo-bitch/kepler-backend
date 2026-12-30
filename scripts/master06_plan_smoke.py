"""Run inside the local Worker smoke between the second and third signatures."""
from uuid import uuid4


def command(detail, tasks):
    summary = detail['departure']
    return dict(expectedRevision=summary['revision'], planRevision=summary['planRevision'],
                mode=summary['mode'], groups=detail['groups'], tasks=tasks,
                currency=detail['currency'], budgetMinor=detail['budgetMinor'])


def current(detail, thread_id, revision, amount):
    rows = [row for row in detail['contracts'] if row['id'] == thread_id]
    assert len(rows) == 1
    rate = rows[0]
    assert rate['revision'] == revision and rate['partnerRevision'] == 1
    assert rate['tariffMinor'] == amount and rate['currency'] == 'USD'
    assert rate['component'] == 'hotel' and rate['unit'] == 'room_night'
    assert len(rate['editionDigest']) == 64 and rate['supplierOrg']
    if rate.get('importID'):
        assert not any(c['id'] == rate['importID'] for c in detail['contracts'])
    return rate


def initial(call, org, desktop, thread_id):
    path = org + '/departures'
    for departure in call('GET', path, headers=desktop)['items']:
        if departure.get('stale') or departure.get('archived'):
            continue
        url = path + '/' + departure['id']
        detail = call('GET', url, headers=desktop)
        if all(t['assignmentValid'] for t in detail['tasks']):
            break
    else:
        raise AssertionError('Expected an active departure for the planning test')
    rate = current(detail, thread_id, 2, 15000)
    day = departure['startDay']
    owner = next(x for x in detail['members'] if x['role'] == 'owner')
    task = dict(id=str(uuid4()), title='Rooms in Makkah', component='hotel', route='manual',
                dueDay=day-7, serviceDay=day, assigneeID=owner['id'], memberToken=owner['token'],
                groupID=detail['groups'][0]['id'], status='todo', contractID=thread_id,
                contractRevision=2, partnerRevision=1, tariff=dict(rate, tariffMinor=1))
    original = detail['tasks']
    call('PUT', url, command(detail, original+[task]), desktop, status=409)
    task['editionDigest'] = rate['editionDigest']
    saved = call('PUT', url, command(detail, original+[task]), desktop)
    assert saved['tasks'][-1]['tariff'] == rate
    return url, original, task, rate


def updated(call, org, desktop, thread_id, state):
    url, original, task, old = state
    assert url.startswith(org + '/departures/')
    detail = call('GET', url, headers=desktop)
    fresh = current(detail, thread_id, 3, 17000)
    assert fresh['editionDigest'] != old['editionDigest']
    assert detail['tasks'][-1]['tariff'] == old
    for change in (dict(id=str(uuid4())), dict(groupID=detail['groups'][1]['id']),
                   dict(serviceDay=task['serviceDay']+1), dict(contractRevision=3)):
        call('PUT', url, command(detail, original+[dict(task, **change)]), desktop, status=409)
    extra = dict(task, id=str(uuid4()), title='Additional rooms', contractRevision=3,
                 editionDigest=fresh['editionDigest'])
    combined = call('PUT', url, command(detail, original+[task, extra]), desktop)
    assert [x['tariff'] for x in combined['tasks'][-2:]] == [old, fresh]
    restored = call('PUT', url, command(combined, original), desktop)
    assert restored['tasks'] == original
    print('PASS signed terms: authenticated edition, legacy price, no cross-task/date/group reuse')
