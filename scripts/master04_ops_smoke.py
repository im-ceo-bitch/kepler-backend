"""Use synthetic accounts and a blank JPEG against the compiled local Worker."""
import base64
import uuid


def exercise(call, org, desktop, phone, colleague, path, detail):
    from master03_sale_smoke import JPEG

    def get(route, actor=desktop, status=200):
        return call('GET', route, headers=actor, status=status)

    sid = detail['sale']['id']
    dep = detail['sale']['groupID']
    base = org + '/journey/' + dep
    guide = base + '/guide'
    plan = org + '/departures/' + dep
    p = get(plan)
    d = p['departure']
    one, two = p['groups']
    staff = next(m for m in p['members'] if m['role'] == 'operator')
    get(guide+'/page/0', colleague, 403)
    task = dict(id=str(uuid.uuid4()), title='Guide', route='manual', component='guide',
                dueDay=d['startDay']-1, serviceDay=d['startDay'], status='todo', groupID=one['id'],
                assigneeID=staff['id'], memberToken=staff['token'], assignmentValid=True)
    call('PUT', plan, dict(expectedRevision=d['revision'], planRevision=d['planRevision'],
                            mode=d['mode'], groups=p['groups'], tasks=p['tasks']+[task],
                            budgetMinor=p['budgetMinor'], currency=p['currency']), desktop)
    page = get(base+'/page/0', phone)
    assert page['canManage'] and page['role']=='manager' and len(page['items'])==3
    assert page['items'][0]['name']=='Aziz Tester' and all(i['verified'] for i in page['items'])
    assert not get(guide+'/page/0', colleague)['items']
    revision = page['revision']

    def update(part, body, actor=desktop, status=200, at=None):
        nonlocal revision
        endpoint = guide if actor is colleague else base
        params = dict(body, expectedRevision=revision if at is None else at)
        result = call('PUT', endpoint + part, params, actor, status=status)
        if status == 200:
            revision += 1
            assert result['revision']==revision
        return result

    group = '/group/'+one['id']
    info = dict(bus='Bus 17', meeting='Gate A', meetingAt=d['startDay']*86400+3600,
                program='Transfer\nArrival', guideName='Test Guide', guidePhone='+998900000001')
    update(group, info, status=422)
    update(group, dict(info,guideConsent=True))
    assert get(base+'/clock',phone)['revision']==revision
    get(base+'/page/1/'+str(revision-1),phone,409)
    person = '/person/'+sid+'/'
    assignment = dict(makkahHotel='Hotel One',makkahRoom='101',madinahHotel='Hotel Two',madinahRoom='301',
                      groupID=one['id'],sharePhone=False)
    update(person+'1', assignment, phone, 409, at=revision-1)
    update(person+'1', assignment, phone)
    update(person+'2', dict(assignment,sharePhone=True))
    update(person+'3', dict(assignment,groupID=two['id']))
    update(person+'1', assignment, colleague, 403)
    check = '/check/'+sid+'/'
    update(check+'3', dict(attendance='present',issue=''), colleague,404)
    update(check+'2', dict(attendance='absent',issue='Delayed at gate'), colleague)
    update(check+'2', dict(attendance='present',issue=''), colleague,409)
    assert get(base+'/page/0')['items'][1]['issue']=='Delayed at gate'
    update(check+'2', dict(attendance='present',issue=''), phone)
    doc = '/document/'+sid+'/1/voucher'
    command = dict(name='Aziz Tester',verified=True,pages=[JPEG])
    update(doc, dict(command,name='Ilhom Tester'),status=422)
    update(doc, dict(command,pages=['invalid']),status=422)
    update(doc, command, colleague,403)
    update(doc, command)
    old = str(revision)
    update(doc, command,status=409)
    update(doc+'/revoke', dict(version=revision))
    get(base+doc+'/'+old,phone,404)
    update(doc, command,phone)
    get(base+doc+'/'+old,phone,404)
    get(guide+doc+'/'+str(revision),colleague,403)
    assert base64.b64decode(get(base+doc+'/'+str(revision))['pdf']).startswith(b'%PDF')
    limited = get(guide+'/page/0',colleague)
    assert limited['role']=='guide' and len(limited['groups'])==1 and len(limited['items'])==2
    assert limited['groups'][0]['bus']=='Bus 17'
    assert limited['items'][0]['phone'] is None and limited['items'][1]['phone']==detail['contact']['phone']
    assert all(not i['documents'] and not {'passport','paid','total','email','backupPhone','fields'}.intersection(i)
               for i in limited['items'])
    assert get(base+'/page/0')['items'][0]['documents'][0]['version']==revision
    print('PASS scoped guide, rooming, phone consent, check-in, incident, name gate, issue/revoke/reissue')
    return get(path)
