"""Team assertions executed by the local, compiled native business smoke test."""

BIZ = '/api/business/v1/'


def exercise(call, org, a, b):
    call('POST', org + '/invites', {'role': 'owner'}, a, status=400)
    call('POST', org + '/invites', {'role': 'cashier'}, b, status=403)
    for role in ('guide', 'cashier'):
        offered = call('POST', org + '/invites', {'role': role}, a)['items'][0]
        assert offered['role'] == role
        row = next(item for item in call('GET', org + '/team', headers=a)['items']
                   if item['id'] == offered['id'])
        assert row['role'] == 'viewer' and row['assignedRole'] == role and row['member'] is None
        path = org + '/team/' + row['id']
        call('PATCH', path, dict(role='guide', version=row['version']), a, status=409)
        call('POST', path + '/revoke', dict(version=row['version']), a)
        call('POST', path + '/revoke', dict(version=row['version']), a, status=409)


def specialist_tasks(call, org, a, b, component):
    """A different duty must never restore even the same employee's former task."""
    import uuid
    calendar = org + '/departures'
    assert call('GET', calendar, headers=b)['items'] == []
    summary = call('GET', calendar, headers=a)['items'][0]
    path = calendar + '/' + summary['id']
    full = call('GET', path, headers=a)
    who = next(member for member in full['members'] if member['role'] == 'viewer'
               and member['cashier' if component == 'cash' else 'guide'])
    task = dict(id=str(uuid.uuid4()), title=component, component=component, route='manual',
                dueDay=summary['startDay']-1, serviceDay=summary['startDay'], status='todo',
                assigneeID=who['id'], memberToken=who['token'], groupID=full['groups'][0]['id'])
    plan = dict(expectedRevision=summary['revision'], planRevision=summary['planRevision'],
                mode='manual', groups=full['groups'], tasks=[task], budgetMinor=770000, currency='USD')
    denied = call('PUT', path, dict(plan, tasks=[dict(task, component='hotel')]), a, status=409)
    assert denied['error'] == 'MEMBER_CHANGED'
    saved = call('PUT', path, plan, a)
    view = call('GET', path, headers=b)
    assert not view['canManage'] and len(view['tasks']) == 1 and view['groups'] == full['groups'][:1]
    assert 'budgetMinor' not in view and not view['contracts'] and not view['members']
    assert 'tariff' not in view['tasks'][0] and 'memberToken' not in view['tasks'][0]
    update = dict(expectedRevision=saved['departure']['revision'], planRevision=summary['planRevision'], status='doing')
    changed = call('PUT', path+'/tasks/'+task['id'],update,b)
    assert changed['tasks'][0]['status']=='doing'
    assert call('GET', path, headers=a)['tasks'][0]['status']=='doing'
    print('PASS scoped task for', component)


def rejoin(call, org, a, b):
    offer = call('POST', org + '/invites', dict(role='cashier', email='user0@example.invalid'), a)
    token = dict(token=offer['invitationToken'])
    assert call('POST', BIZ + 'invitation/preview', token, b)['items'][0]['assignedRole'] == 'cashier'
    joined = call('POST', BIZ + 'accept', token, b)['items'][0]
    assert joined['role'] == 'viewer'
    assert call('POST', BIZ + 'accept', token, b)['items'] == [joined]
    assert not call('POST', BIZ + 'invitation/preview', token, b)['items']
    row = call('GET', BIZ + 'organizations', headers=b)['items'][0]
    assert row['role'] == 'viewer' and row['cashierAssigned'] == 1 and row['guideAssigned'] == 0
    call('GET', org + '/planning', headers=b, status=403)
    call('GET', org + '/team', headers=b, status=403)
    call('GET', org + '/active-sales', headers=b, status=403)
    call('GET', org + '/ops/overview', headers=b, status=503)
    assert call('GET', org + '/finance', headers=b)['cashier']
    specialist_tasks(call, org, a, b, 'cash')
    path = org + '/team/' + offer['items'][0]['id']
    change = dict(role='guide', version=joined['version'])
    call('PATCH', path, change, b, status=403)
    new = call('PATCH', path, change, a)['items'][0]
    assert new['role'] == 'guide' and new['version'] == joined['version'] + 1
    call('PATCH', path, change, a, status=409)
    row = call('GET', BIZ + 'organizations', headers=b)['items'][0]
    assert row['role'] == 'viewer' and row['cashierAssigned'] == 0 and row['guideAssigned'] == 1
    call('GET', org + '/finance/revision', headers=b, status=403)
    call('GET', org + '/active-sales', headers=b, status=403)
    call('GET', org + '/ops/overview', headers=b, status=503)
    specialist_tasks(call, org, a, b, 'guide')
    call('POST', path + '/revoke', dict(version=new['version']), a)
    call('POST', BIZ + 'accept', token, b, status=409)
    assert not call('GET', BIZ + 'organizations', headers=b)['items']
