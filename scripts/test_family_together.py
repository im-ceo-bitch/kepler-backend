"""Compiled Worker with isolated D1 bindings. No production credentials or data."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.request import Request
import json
import sqlite3
import subprocess
import tempfile
import time
import uuid

from local_runtime import free_port, local_env, local_worker, open_local
from smoke_client_runtime import ROOT, EXTRA
from test_family_access import seed, key, TRAVEL, FIRST, OWNER, SENDER, FLYER, STAYER, MEMBER, USER


def exercise(base, state):
    guest = key()

    def call(op, actor=SENDER, error=None, race=False, **body):
        headers = {'Content-Type': 'application/json'}
        if actor and actor != guest:
            headers['Authorization'] = 'Bearer ' + actor
        if actor == guest or op == 'upgrade':
            headers['X-Family-Session'] = guest
        request = {'action': 'upgrade'} if op == 'upgrade' else dict(action='together', op=op, **body)
        url = base + '/api/package/family/invitations'
        with open_local(Request(url, data=json.dumps(request).encode(), headers=headers), 12) as r:
            result = json.load(r)
            assert 'no-store' in r.headers.get('Cache-Control', '')
            assert not any(k in json.dumps(result) for k in ('PRIVATE', 'principal', 'key_hash', 'token_hash', guest))
            if race:
                return r.status
            if error:
                assert r.status >= 400 and result.get('error') == error, (op, r.status, result, error)
            else:
                assert r.status == 200 and result.get('ok') is True, (op, r.status, result)
            return result

    def inspect(sql, *args):
        for item in state.rglob("*.sqlite"):
            with sqlite3.connect(item.as_uri() + "?mode=ro", uri=True) as db:
                if db.execute("SELECT 1 FROM sqlite_schema WHERE name='family_push_outbox_v8'").fetchone():
                    return db.execute(sql, args).fetchall()
        raise AssertionError("Missing family database")

    def receipt(kind, target, attempts=1):
        for _ in range(80):
            events = inspect("""SELECT event_id,attempts,state,lease FROM family_push_outbox_v8
                               WHERE target=? AND kind=? ORDER BY at_ms DESC""", target, kind)
            if events and events[0][1] >= attempts and events[0][3] is None:
                event, tries, status, _ = events[0]
                assert uuid.UUID(event).version == 4 and status == "pending", events
                return event
            time.sleep(.1)
        raise AssertionError((kind, events))

    def issue():
        code = key()
        result = call('issue', requestKey=code, bookingID=TRAVEL)
        assert result['code'] == code and 0 < result['expiresAt'] - now() <= 120_000
        return code

    def now():
        return int(time.time() * 1000)

    def member(actor, ident):
        room = next(r for r in call('list', actor)['rooms'] if r['id'] == scope['roomID'])
        return next(m for m in room['members'] if m['id'] == ident)

    assert call('list', guest)['rooms'] == []
    call('issue', guest, requestKey=key(), bookingID=TRAVEL, error='ACCOUNT_REQUIRED')
    call('issue', MEMBER, requestKey=key(), bookingID=TRAVEL, error='OWNER_REQUIRED')
    call('issue', OWNER, requestKey=key(), bookingID='IUM-2099-CANCEL', error='TRIP_UNAVAILABLE')
    cancelled = issue()
    call('cancel', code=cancelled)
    call('preview', guest, code=cancelled, error='INVITE_USED')
    old, code = issue(), issue()
    call('preview', guest, code=old, error='INVITE_USED')
    assert call('issue', requestKey=code, bookingID=TRAVEL)['code'] == code
    assert set(call('preview', guest, code=code)) == {'ok', 'host', 'expiresAt'}
    assert not call('status', code=code)['claimed']
    call('status', OWNER, code=code, error='ACCESS_DENIED')
    call('join', guest, code=code, error='AGE_REQUIRED')
    call('join', SENDER, code=code, adult=True, error='WRONG_RECIPIENT')
    joined = call('join', guest, code=code, label='Guest', adult=True)['room']
    assert 'bookingID' not in joined and TRAVEL not in json.dumps(joined)
    assert call('join', guest, code=code, adult=True)['room'] == joined
    call('join', OWNER, code=code, adult=True, error='INVITE_USED')
    host, pupil = joined['owner'], joined['me']
    scope = dict(roomID=joined['id'])
    status = call('status', code=code)
    assert status['claimed'] and status['room']['bookingID'] == TRAVEL
    assert member(guest, host) == dict(id=host, name='Traveller', sound=False)
    assert not member(SENDER, pupil).get('point')
    call('signal', MEMBER, **scope, kind='help', error='ACCESS_DENIED')
    print('PASS QR issue, replacement, cancellation, preview, membership, first installation, privacy')

    other = call('join', OWNER, code=issue(), adult=True)['room']
    third = other['me']
    assert len(other['members']) == 3
    separate = call('issue', OWNER, requestKey=key(), bookingID=FIRST)['room']
    assert separate['id'] != joined['id'] and separate['bookingID'] == FIRST
    call('askNearby', OWNER, roomID=separate['id'], target=host, error='ACCESS_DENIED')
    call('leave', OWNER, roomID=separate['id'])
    call('remove', OWNER, **scope, target=pupil, error='ACCESS_DENIED')
    installation, token = key(), key()
    endpoint = dict(installation=installation, enabled=True, token=token, locale='ru', environment='development')
    call('push', guest, **endpoint, revision=0, error='INVALID_REQUEST')
    call('push', guest, **dict(endpoint, token="bad"), revision=1, error='INVALID_REQUEST')
    call('push', None, **endpoint, revision=1, error='ACCESS_DENIED')
    racing = dict(endpoint, installation=key(), token=key())
    with ThreadPoolExecutor(max_workers=2) as pool:
        enabling = pool.submit(call, 'push', guest, race=True, **racing, revision=1)
        disabling = pool.submit(call, 'push', None, race=True, installation=racing['installation'],
                                enabled=False, revision=2)
        assert disabling.result() == 200 and enabling.result() in [200, 409]
    assert not inspect("SELECT 1 FROM family_push_devices_v8 WHERE device_token=?", racing['token'])
    call('push', MEMBER, **endpoint, revision=1, error='ACCESS_DENIED')
    call('push', guest, **endpoint, revision=1)
    call('push', guest, **endpoint, revision=1)
    call('push', OWNER, **endpoint, revision=1, error='ACCESS_CHANGED')
    call('push', None, installation=installation, enabled=False, revision=2)
    call('push', guest, **endpoint, revision=1, error='ACCESS_CHANGED')
    assert not inspect("SELECT 1 FROM family_push_devices_v8")
    call('push', guest, **endpoint, revision=3)
    host_endpoint = dict(endpoint, installation=key(), token=key(), environment='production')
    call('push', SENDER, **host_endpoint, revision=1)
    assert len(inspect("SELECT 1 FROM family_push_devices_v8")) == 2
    call('resolve', guest, eventID='bad', error='INVALID_REQUEST')
    call('resolve', guest, eventID=str(uuid.uuid4()), error='ACCESS_DENIED')
    coords = dict(latitude=21.42, longitude=39.82)
    meeting = call('meeting', guest, **scope, label='Gate 5', **coords)['room']['meeting']
    assert meeting['label'] == 'Gate 5'
    first_alert = receipt('meeting', host)
    tap = call('resolve', SENDER, eventID=first_alert.upper())
    assert tap['kind'] == 'meeting' and tap['room']['meeting'] == meeting
    call('resolve', guest, eventID=first_alert, error='ACCESS_DENIED')
    call('meeting', guest, **scope, label='Gate 5', **coords)
    assert inspect("SELECT event_id FROM family_push_outbox_v8") == [(first_alert,)]
    assert receipt('meeting', host, 2) == first_alert
    print('PASS opt-in/out, stable retries, anonymous opt-out, session-scoped receipt and stale revision rejection')
    for signal in ('help', 'ok', 'going', 'arrived'):
        call('signal', OWNER, **scope, kind=signal)
        assert member(guest, third)['signal'] == signal
        if signal == 'help':
            help_event = receipt('help', pupil)
            call('push', guest, **endpoint, revision=4)
            res = call('resolve', guest, eventID=help_event)
            assert res['kind'] == 'help' and 'bookingID' not in res['room']
            call('resolve', OWNER, eventID=help_event, error='ACCESS_DENIED')
        elif signal == 'ok':
            call('resolve', guest, eventID=help_event, error='ACCESS_DENIED')
    call('meeting', **scope, label='Gate 9', **coords)
    call('resolve', SENDER, eventID=first_alert, error='ACCESS_DENIED')
    assert 'signal' not in member(guest, third)
    call('signal', OWNER, **scope, kind='help')
    call('signal', OWNER, **scope, kind='clear')
    assert 'signal' not in member(SENDER, third)
    print('PASS separate booking, room isolation, meeting point, arrival and help')

    until = now() + 600_000
    stopped, stream = key(), key()
    call('stop', **scope, requestKey=stopped)
    call('start', **scope, requestKey=stopped, until=until, targets=[pupil], error='ACCESS_CHANGED')
    call('start', **scope, requestKey=stream, until=until, targets=[pupil])
    call('start', **scope, requestKey=stream, until=until, targets=[third], error='ACCESS_CHANGED')
    point = dict(requestKey=stream, accuracyMeters=6.5, batteryPercent=49, measuredAt=now(), **coords)
    call('position', guest, **scope, **point, error='ACCESS_CHANGED')
    call('position', **scope, **point)
    assert member(guest, host)['point']['batteryPercent'] == 49
    assert 'until' not in member(OWNER, host) and 'point' not in member(OWNER, host)
    call('stop', **scope, requestKey=stopped)
    assert member(guest, host)['until'] == until
    call('stop', **scope, requestKey=stream)
    assert 'point' not in member(guest, host)
    call('position', **scope, **point, error='ACCESS_CHANGED')
    print('PASS explicit recipients, no implicit location, stop-before-start and stale publisher rejection')

    call('askSound', **scope, target=pupil, error='ACCESS_DENIED')
    call('sound', guest, **scope, enabled=True)
    for kind in ('Sound', 'Nearby'):
        request = kind.lower() + 'From'
        call('ask' + kind, **scope, target=pupil)
        call('ask' + kind, **scope, target=pupil, error='RATE_LIMITED')
        event = receipt('ask' + kind, pupil)
        assert call('resolve', guest, eventID=event)['kind'] == 'ask' + kind
        at = member(guest, pupil)[kind.lower() + 'At']
        assert request not in member(OWNER, pupil)
        stale = 'ACCESS_CHANGED' if kind == 'Sound' else None
        call('clear' + kind, guest, **scope, target=host, at=at - 1, error=stale)
        assert member(guest, pupil)[request] == host
        call('clear' + kind, guest, **scope, target=host, at=at)
        call('clear' + kind, guest, **scope, target=host, at=at, error=stale)
        assert request not in member(guest, pupil)
        call('resolve', guest, eventID=event, error='ACCESS_DENIED')
    a, b = 'QUJD' * 3000, 'REVG'
    call('askNearby', guest, **scope, target=host, peer=a)
    call('endPeer', guest, **scope, target=host, peer=b)
    assert member(SENDER, host)['nearbyFrom'] == pupil
    call('endPeer', guest, **scope, target=host, peer=a)
    assert 'nearbyFrom' not in member(SENDER, host)
    call('peer', guest, **scope, target=host, peer=a, error='ACCESS_DENIED')
    call('askNearby', OWNER, **scope, target=pupil, peer=a)
    assert 'peer' not in call('peer', OWNER, **scope, target=pupil, peer=a)
    assert 'peer' not in call('peer', **scope, target=pupil, peer=b)
    assert call('peer', guest, **scope, target=third, peer=b)['peer'] == a
    assert 'nearbyFrom' not in member(guest, pupil)
    call('endPeer', OWNER, **scope, target=pupil, peer=b)
    assert call('peer', guest, **scope, target=third, peer=b)['peer'] == a
    call('endPeer', OWNER, **scope, target=pupil, peer=a)
    assert 'peer' not in call('peer', guest, **scope, target=third, peer=b)
    print('PASS consent, throttling, sender and timestamp checks, bilateral peer exchange with CAS')

    call('upgrade', FLYER)
    assert not inspect("SELECT 1 FROM family_push_devices_v8 WHERE device_token=?", token)
    assert not inspect("SELECT 1 FROM family_push_outbox_v8 WHERE target=?", pupil)
    call('push', guest, **endpoint, revision=5, error='ACCESS_DENIED')
    call('push', FLYER, **endpoint, revision=5)
    other_install = dict(endpoint, installation=key())
    call('push', OWNER, **other_install, revision=1)
    assert len(inspect("SELECT 1 FROM family_push_devices_v8 WHERE device_token=?", token)) == 1
    call('push', FLYER, **endpoint, revision=5, error='ACCESS_CHANGED')
    call('push', None, installation=installation, enabled=False, revision=6)
    assert len(inspect("SELECT 1 FROM family_push_devices_v8 WHERE device_token=?", token)) == 1
    print('PASS tap authorization, stale help and meeting, sound and proximity cancellation, upgrade and token reassignment')
    assert call('list', guest)['rooms'] == []
    assert member(FLYER, pupil)['name'] == 'Guest'
    stream = key()
    call('start', **scope, requestKey=stream, until=until, targets=[third, pupil])
    call('position', **scope, requestKey=stream, measuredAt=now(), accuracyMeters=1, **coords)
    assert all('point' in member(who, host) for who in (FLYER, OWNER))
    call('remove', **scope, target=pupil)
    assert not call('list', FLYER)['rooms']
    call('join', FLYER, code=code, adult=True, error='INVITE_USED')
    fresh = call('join', FLYER, code=issue(), adult=True)['room']
    assert fresh['me'] != pupil and 'point' not in member(FLYER, host)
    call('leave', OWNER, **scope)
    assert 'point' not in member(SENDER, host)
    race_code = issue()
    with ThreadPoolExecutor(max_workers=2) as pool:
        statuses = pool.map(lambda who: call('join', who, race=True, adult=True, code=race_code),
                            (USER, STAYER))
        assert sorted(statuses) == [200, 409]
    call('leave', **scope)
    for who in (SENDER, USER, STAYER, FLYER):
        assert call('list', who)['rooms'] == []
    print('PASS guest upgrade, revocation, rejoin, last-recipient purge, concurrent scans, host dissolution')


def main():
    with tempfile.TemporaryDirectory(prefix='family-together-') as directory:
        tmp=Path(directory)
        env=local_env(tmp)
        state=tmp/'state'
        cfg=json.loads((ROOT/'wrangler.json').read_text())
        cfg.pop('build')
        cfg['vars']=dict(KEPLER_CLIENT_MODE='rust-v1',KEPLER_CLIENT_HOST='127.0.0.1',
                         KEPLER_IDENTITY_PROVIDER_MODE='live-v1')
        cfg['d1_databases']=[dict(binding=name+'_DB',database_name='together-'+name.lower(),
                                  database_id=str(uuid.uuid4())) for name in EXTRA]
        config=ROOT/('.family-together-'+uuid.uuid4().hex+'.generated.json')
        config.write_text(json.dumps(cfg))
        try:
            for name in EXTRA:
                ddl=seed(name)
                f=tmp/(name+'.sql')
                f.write_text(ddl)
                subprocess.run(['wrangler','d1','execute','together-'+name.lower(),'--local','--config',
                                str(config),'--persist-to',str(state),'--file',str(f)],
                               cwd=ROOT,env=env,check=True,stdout=subprocess.DEVNULL,timeout=90)
            with local_worker(ROOT,config,state,env,free_port(),tmp/'worker.log',client=True) as base:
                exercise(base, state)
            verified=False
            for f in state.rglob('*.sqlite'):
                with sqlite3.connect(f.as_uri()+'?mode=ro',uri=True) as db:
                    if db.execute("SELECT 1 FROM sqlite_schema WHERE name='family_rooms_v7'").fetchone():
                        for table in ('rooms', 'members', 'codes', 'streams', 'audience', 'points', 'peers',
                                      'meetings', 'signals', 'requests'):
                            assert not db.execute(f"SELECT 1 FROM family_{table}_v7 LIMIT 1").fetchone(), table
                        assert not db.execute("SELECT 1 FROM family_push_outbox_v8 LIMIT 1").fetchone()
                        verified=True
            assert verified
            print('PASS physical erasure from the local D1 database')
        finally:
            config.unlink(missing_ok=True)


if __name__=='__main__':
    main()
