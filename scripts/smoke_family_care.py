"""Pass real observer submissions between the client and admin Workers on disposable D1."""
import json
from pathlib import Path
from secrets import token_hex
import subprocess
import tempfile
from urllib.request import Request
from uuid import uuid4

from local_runtime import free_port, local_env, local_worker, open_local
from smoke_client_runtime import ROOT, EXTRA
from smoke_package_admin import session
from test_family_access import seed, OWNER, FIRST, SECOND


def check_client(base):
    def send(action, guest=None, **body):
        headers = {'Content-Type': 'application/json'}
        if guest:
            headers['X-Family-Session'] = guest
        else:
            headers['Authorization'] = 'Bearer ' + OWNER
        raw = json.dumps(dict(action=action, **body)).encode()
        with open_local(Request(base+'/api/package/family/invitations', data=raw, headers=headers), 15) as r:
            answer = json.load(r)
            assert r.status == 200 and answer['ok'], (action, r.status, answer.get('error'))
            return answer
    private = [FIRST, SECOND, OWNER, 'Private', 'private-plan', 'private-document', 'passport']
    for label in ('active', 'revised', 'withdrawn', 'unselected'):
        guest = token_hex(32)
        access = dict(rights=['status', 'route'], duration='trip', locationPaused=False)
        invitation = send('issue', bookingID=FIRST, adult=True, requestKey=token_hex(32), access=access)
        received = send('accept', guest, adult=True, code=invitation['code'],
                        revision=invitation['item']['revision'])['item']
        grant = dict(id=received['id'], revision=received['revision'])
        send('confirm', **grant, code=received['verificationCode'])
        care = dict(requestKey=token_hex(32), language='en', contact='', message='Help', name=label,
                    shareName=label != 'unselected', shareDates=label != 'unselected', shareStatus=False)
        for _ in range(2):
            assert send('care', guest, **grant, care=care) == {'ok': True}
        if label == 'withdrawn':
            send('revoke', **grant)
        elif label == 'revised':
            send('update', **grant, paused=False, access=dict(access, rights=['route']))
        private.extend([guest, invitation['code'], grant['id'], care['requestKey']])
    with open_local(Request(base+'/api/admin/package/care-requests'), 15) as r:
        assert r.status == 404
    return private


def check_staff(base, key, private):
    url = base+'/api/admin/package/care-requests'
    with open_local(Request(url), 15) as r:
        assert r.status == 401
    with open_local(Request(url, headers={'Cookie': session(key)}), 15) as r:
        assert r.status == 200 and 'no-store' in r.headers['Cache-Control']
        requests = json.load(r)['requests']
    assert len(requests) == 4
    assert {r['contact_name'] for r in requests} == {'active', 'revised', 'withdrawn', 'unselected'}
    for ticket in requests:
        assert ticket['request_type'] == 'FAMILY_CARE' and ticket['source'] == 'ios_family'
        assert ticket['account_id'] is None and not ticket['contact_phone']
        assert ticket['notes'] == 'Help'
        assert set(json.loads(ticket['payload_json'])) == {'clientRequestID', 'fingerprint', 'contactEmail'}
        assert all(value not in json.dumps(ticket) for value in private)
        if ticket['contact_name'] == 'active':
            assert ticket['familyContext'] == dict(name='Pilgrim', startDate='2099-02-01', endDate='2099-02-15')
        else:
            assert 'familyContext' not in ticket
    print('PASS: client and staff isolation, exact opt-in context, withdrawal, edited grant and idempotent retry')


def main():
    with tempfile.TemporaryDirectory() as folder:
        tmp = Path(folder)
        state, env = tmp/'state', local_env(tmp)
        config = ROOT/('.family-care-'+uuid4().hex+'.generated.json')
        cfg = json.loads((ROOT/'wrangler.json').read_text())
        cfg.pop('build')
        cfg['vars'] = dict(KEPLER_CLIENT_MODE='rust-v1', KEPLER_CLIENT_HOST='127.0.0.1',
                           KEPLER_IDENTITY_PROVIDER_MODE='live-v1')
        cfg['d1_databases'] = [dict(binding=name+'_DB', database_name='care-'+name.lower(),
                                    database_id=str(uuid4())) for name in EXTRA]
        config.write_text(json.dumps(cfg))
        try:
            for name in EXTRA:
                ddl = seed(name)
                if name == 'BOOKINGS':
                    ddl += '\nINSERT INTO staff_recovery_state(id,credential_version) VALUES(1,2);'
                src = tmp/(name+'.sql')
                src.write_text(ddl)
                subprocess.run(['wrangler', 'd1', 'execute', 'care-'+name.lower(), '--local', '--config', str(config),
                                '--persist-to', str(state), '--file', str(src)], cwd=ROOT, env=env, check=True,
                               stdout=subprocess.DEVNULL, timeout=90)
            with local_worker(ROOT, config, state, env, free_port(), tmp/'client.log', client=True) as base:
                private = check_client(base)
            key = token_hex(32)
            cfg['vars'] = dict(KEPLER_PACKAGE_ADMIN_MODE='rust-v1', KEPLER_PACKAGE_ADMIN_HOST='127.0.0.1',
                               IUMRAH_SESSION_SECRET=key)
            config.write_text(json.dumps(cfg))
            with local_worker(ROOT, config, state, env, free_port(), tmp/'admin.log', admin=True) as base:
                check_staff(base, key, private)
        finally:
            config.unlink(missing_ok=True)


if __name__ == '__main__':
    main()
