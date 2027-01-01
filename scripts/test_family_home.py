"""Block 04 HTTP fixtures for use with test_family_access.py's isolated Worker."""
from datetime import datetime, timedelta, timezone
from hashlib import sha256
import json
from secrets import token_hex


def token():
    return token_hex(32)


def digest(text):
    return sha256(text.encode()).hexdigest()


PARENT, PARTNER, HOME, FRIEND, COUSIN = [token() for _ in range(5)]
LIVE, OTHER = 'IUM-2099-FAMILY', 'IUM-2099-BRANCH'
ARCHIVES = ['finished', 'sync', 'cutoff', 'cancelled', 'paused', 'early', 'no-consent']
GRANTS = {name: token() for name in ARCHIVES}
OBSERVER = token()


def home_seed(name):
    now = datetime.now(timezone.utc)
    start = (now - timedelta(days=5)).date().isoformat()
    end = (now + timedelta(days=5)).date().isoformat()
    yesterday = (now - timedelta(days=1)).date().isoformat()
    ms = int(now.timestamp()*1000)
    if name == 'BOOKINGS':
        snapshot = json.dumps(dict(generatorTrace=dict(
            outbound=dict(flightNumbers='XY234', origin='TAS', destination='JED',
                          departureAt=start+'T11:00:00Z')),
            includedServices=['transfer', 'PRIVATE'], pilgrimProfile={'name':'PRIVATE'}))
        commands = []
        for booking in [LIVE, OTHER, *ARCHIVES]:
            status = 'IN_TRIP'
            if booking in ('sync', 'paused', 'early', 'no-consent'):
                status = 'COMPLETED'
            if booking == 'cancelled':
                status = 'CANCELLED'
            last = yesterday if booking == 'cutoff' else end
            commands.append(f"""
            INSERT INTO bookings(id,access_token_hash,status,created_at,updated_at,lang,plan_id,total_cents,
                per_pilgrim_cents,traveler_count,rooms,origin_code,outbound_destination,return_origin,
                start_date,end_date,payload_json,makkah_hotel)
            VALUES('{booking}','{digest(token())}','{status}','2026','2026','ru','PRIVATE',90000,45000,
                2,1,'TAS','JED','JED','{start}','{last}','{snapshot}','Dar Al Tawhid');""")
        return '\n'.join(commands)
    if name != 'HOTELS':
        return ''
    commands = []
    for i, actor in enumerate([PARENT, PARTNER, HOME, FRIEND, COUSIN], 10):
        commands.append(f"""
            INSERT INTO pilgrims(id,first_name) VALUES({i},'Person');
            INSERT INTO iumrah_account_sessions(token_hash,pilgrim_id,created_at,expires_at,last_used_at)
            VALUES('{digest(actor)}',{i},'2025','2099-10-10T00:00:00.000Z','2025');
            INSERT INTO iumrah_client_account_emails VALUES({i},'home{i}@example.org','home{i}@example.org','2025','2025');""")
    for booking in [LIVE, OTHER, *ARCHIVES]:
        who = 14 if booking == OTHER else 10
        commands.append(f"""INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id,status)
                            VALUES('trip-{booking}','{booking}',{who},'in_trip');""")
    commands.append(f"""
        INSERT INTO family_participants_v3 VALUES('{LIVE}',10,11,1);
        INSERT INTO family_observers_v2 VALUES('{OBSERVER}',12,1,1);
        INSERT INTO trip_flights(booking_id,direction,flight_number,departure_airport_iata,arrival_airport_iata,
            scheduled_departure_utc,scheduled_arrival_utc,verified_at,status)
        VALUES('{LIVE}','outbound','HY 333','TAS','JED','{start}T08:00:00Z','{start}T13:00:00Z','{start}T06:00:00Z','scheduled');
        UPDATE trip_flights SET scheduled_departure_utc='{start}T09:00:00Z', last_checked_at='{start}T07:00:00Z'
            WHERE booking_id='{LIVE}';
        UPDATE trip_flights SET status='landed',last_checked_at='{start}T13:01:00Z' WHERE booking_id='{LIVE}';
        UPDATE trip_flights SET last_checked_at='{start}T13:04:00Z' WHERE booking_id='{LIVE}';
        INSERT INTO booking_itinerary_items(id,booking_id,date_local,title,notes,created_at,updated_at)
            VALUES('{LIVE}-hotel-transfer','{LIVE}','{end}','PRIVATE','PRIVATE','2026','2026');
        INSERT INTO booking_itinerary_times_v3 VALUES('{LIVE}','{LIVE}-hotel-transfer','10:15',NULL);
        INSERT INTO booking_operations_audit_v3(id,booking_id,action,target_id,actor,created_at)
            VALUES('save','{LIVE}','itinerary_saved','PRIVATE','PRIVATE','2026');
    """)
    for booking, grant in GRANTS.items():
        rights = ['hotels','location','signals','total','nextEvents','saveTemplate','notifications']
        if booking != 'no-consent':
            rights.append('summary')
        if booking in ('finished','sync'):
            rights.extend(['flights','route'])
        deadline = ms-1234 if booking == 'early' else ms+86400000*5
        policy = json.dumps(dict(rights=rights, duration='trip'))
        commands.append(f"""
            INSERT INTO family_invitations_v2(id,code_hash,owner_id,booking_id,observer_id,state,created_ms,expires_ms,changed_ms)
            VALUES('{grant}','{digest(token())}',10,'{booking}','{OBSERVER}','active',1,2,2);
            INSERT INTO family_permissions_v3(invitation_id,policy_json,paused,deadline_ms,edited_ms)
            VALUES('{grant}','{policy}',{int(booking=='paused')},{deadline},1);
            INSERT INTO family_points_v3 VALUES('{grant}',1,{ms-1},{ms+80000},21,39,10,85);
            INSERT INTO family_signals_v4 VALUES('{grant}',1,'help',{ms-1},{ms+80000});
        """)
    commands.append("UPDATE pilgrim_trips SET status='completed' WHERE booking_id='finished';")
    return '\n'.join(commands)


def verify_home(call):
    def inbox(actor=HOME):
        items = call('list', actor)['received']
        raw = json.dumps(items)
        assert not any(s in raw for s in ['PRIVATE', 'bookingID', OBSERVER, LIVE, OTHER])
        result = {item['id']: item for item in items}
        assert len(result) == len(items)
        return result

    def invite(sender, receiver, rights, booking=LIVE):
        address = 12 if receiver == HOME else 13
        offer = call('issue', sender, requestKey=token(), adult=True, bookingID=booking,
                     contact=f'home{address}@example.org', access=dict(duration='trip',rights=rights))
        return call('accept', receiver, adult=True, code=offer['code'], revision=1)['item']

    def update(sender, item, rights=None, paused=False):
        access = dict(item['access'])
        if rights is not None:
            access['rights'] = rights
        return call('update', sender, id=item['id'], revision=item['revision'],
                    paused=paused, access=access)['item']

    def signal(sender, item, kind, error=None):
        return call('signal', sender, id=item['id'], revision=item['revision'], kind=kind, error=error)

    recaps = inbox()
    expected = {GRANTS[k] for k in ('finished','sync','cutoff')}
    assert set(recaps) == expected, [k for k,v in GRANTS.items() if v in recaps]
    assert set(i['id'] for i in call('list',PARENT)['sent'] if i['state']=='completed') == expected
    for item in recaps.values():
        assert item['state']=='completed'
        assert not set(item) & {'validUntil','canSendSignal','canSendLocation','groupKey','tripStatus'}
        serialized = json.dumps(item)
        assert not any(key in serialized for key in ('departureAt','events','location"','signal','Cents','Template','notifications'))
    assert set(recaps[GRANTS['cutoff']]['details'])=={'hotels'}
    assert 'startDate' not in recaps[GRANTS['cutoff']]
    assert set(recaps[GRANTS['sync']]['details'])=={'hotels','flights','route'}
    call('template',HOME,id=GRANTS['finished'],purpose='save',revision=1,error='TRIP_UNAVAILABLE')
    for op in ('events','notifications','history'):
        call(op,HOME,id=GRANTS['finished'],error='TRIP_UNAVAILABLE')
    call('revoke',PARTNER,id=GRANTS['finished'],error='OWNER_REQUIRED')
    call('leave',FRIEND,id=GRANTS['sync'],error='WRONG_RECIPIENT')
    call('revoke',PARENT,id=GRANTS['finished'])
    call('leave',HOME,id=GRANTS['sync'])
    assert set(inbox())=={GRANTS['cutoff']}
    print('PASS: completed recaps across both sources and date cap, consent, pause, expiry, revoke and leave')

    rights = ['sharedTrip','route','flights','pastEvents','nextEvents','notifications','transfers']
    parent = invite(PARENT, HOME, rights)
    other = invite(COUSIN, HOME, ['sharedTrip','hotels'],OTHER)
    member = invite(PARTNER, HOME, ['signals'])
    assert all('groupKey' not in item for item in inbox().values())
    events=parent['details']['events']
    assert [e['kind'] for e in events]==['scheduleChanged','departure','arrival','landed','transfer']
    assert [e['source'] for e in events]==['change','schedule','schedule','carrier','schedule']
    assert events[0]['at'].endswith('07:00:00Z') and events[3]['at'].endswith('13:01:00Z')
    assert all(e['leg']=='outbound' for e in events[:-1])
    assert [e['zone'] for e in events]==['Asia/Tashkent']*2+['Asia/Riyadh']*3
    assert events[-1]['at'].endswith('10:15:00+03:00')
    assert call('notifications',HOME,id=parent['id'])['notifications']==events
    assert set(inbox()[other['id']]['details'])=={'hotels'}
    print('PASS: verified schedule revision, stable carrier observation, local zones and saved operator transfer')

    member = update(PARTNER,member,['signals','sharedTrip'])
    assert member['canSendSignal'] is True and 'canSendLocation' not in member
    group=inbox()
    key=group[parent['id']]['groupKey']
    assert key==group[member['id']]['groupKey'] and len(key)==64
    assert 'groupKey' not in group[other['id']] and 'details' not in group[member['id']]
    p2=invite(PARENT, FRIEND, ['sharedTrip'])
    m2=invite(PARTNER, FRIEND, ['sharedTrip','signals'])
    both=inbox(FRIEND)
    assert both[p2['id']]['groupKey']==both[m2['id']]['groupKey']!=key
    signal(PARTNER,parent,'ok','OWNER_REQUIRED')
    signal(PARENT,parent,'help','ACCESS_DENIED')
    signal(PARTNER,member,'unknown','INVALID_REQUEST')
    for kind in ('arrived','ok','help','clear','help'):
        assert signal(PARTNER,member,kind)=={'ok':True}
        details=inbox()[member['id']].get('details',{})
        if kind=='clear':
            assert not details
        else:
            assert set(details)=={'signal'} and details['signal']['kind']==kind
            assert set(details['signal'])=={'kind','at'} and details['signal']['at']>0
        assert 'details' not in inbox(FRIEND)[m2['id']]
    pause = update(PARTNER,member,paused=True)
    assert 'canSendSignal' not in pause
    signal(PARTNER,member,'help','ACCESS_CHANGED')
    signal(PARTNER,pause,'help','ACCESS_DENIED')
    hidden=inbox()
    assert 'details' not in hidden[member['id']] and 'groupKey' not in hidden[parent['id']]
    active=update(PARTNER,pause)
    assert inbox()[active['id']]['groupKey']==key and 'details' not in inbox()[active['id']]
    call('leave',HOME,id=active['id'])
    assert 'groupKey' not in inbox()[parent['id']]
    print('PASS: separate adults and trips, per-viewer consent keys, isolated voluntary messages, pause and erasure')
