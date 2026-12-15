#!/usr/bin/env python3
"""Black-box HTTP smoke tests against local workerd. Never a production URL."""
import json
import os
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BASE = 'http://127.0.0.1:8787'


def request(method, path):
    req = urllib.request.Request(BASE + path, method=method)
    try:
        response = urllib.request.urlopen(req, timeout=3)
    except urllib.error.HTTPError as exc:
        response = exc
    with response:
        return response.status, response.headers, response.read()


def main():
    log = ROOT / '.wrangler' / 'local-smoke.log'
    log.parent.mkdir(exist_ok=True)
    with tempfile.NamedTemporaryFile(mode='w', prefix='.kepler-smoke-', suffix='.json', dir=ROOT) as config, log.open('w') as output:
        settings = json.loads((ROOT / 'wrangler.json').read_text())
        settings.pop('build', None)
        json.dump(settings, config)
        config.flush()
        env = dict(os.environ, CI='true', WRANGLER_SEND_METRICS='false')
        # Do not pass Cloudflare credentials to the local runtime.
        for key in ('CLOUDFLARE_API_TOKEN', 'CLOUDFLARE_ACCOUNT_ID'):
            env.pop(key, None)
        proc = subprocess.Popen([
            'wrangler', 'dev', '--local', '--ip', '127.0.0.1', '--port', '8787',
            '--config', config.name,
        ], cwd=ROOT, env=env, stdout=output, stderr=subprocess.STDOUT, start_new_session=True)
        try:
            deadline = time.monotonic() + 180
            while time.monotonic() < deadline:
                if proc.poll() is not None:
                    raise RuntimeError('workerd exited before ready')
                try:
                    status, _, body = request('GET', '/__kepler/health')
                    if status == 200 and json.loads(body).get('kind') == 'hotel-package-preview':
                        break
                except (OSError, ValueError):
                    pass
                time.sleep(1)
            else:
                raise RuntimeError('local worker not ready')
            cases = [
                ('GET', '/__kepler/health', 200, None),
                ('GET', '/', 200, None),
                ('GET', '/__iumrah/health', 503, 'MIGRATION_INCOMPLETE'),
                ('GET', '/__iumrah/cutover', 503, 'MIGRATION_INCOMPLETE'),
                ('GET', '/api/bookings', 503, 'MODULE_NOT_MIGRATED'),
                ('GET', '/api/accounting', 404, 'NOT_FOUND'),
                ('POST', '/api/bookings', 405, 'METHOD_NOT_ALLOWED'),
                ('DELETE', '/api/package/booking/test', 405, 'METHOD_NOT_ALLOWED'),
                ('HEAD', '/', 200, None),
                ('GET', '/api/package/client/account/session', 503, 'IDENTITY_PREVIEW_DISABLED'),
                ('POST', '/api/package/client/account/logout', 503, 'IDENTITY_PREVIEW_DISABLED'),
                ('GET', '/api/auth/staff/session', 503, 'IDENTITY_PREVIEW_DISABLED'),
                ('POST', '/api/package/client/account/apple/sign-in', 405, 'METHOD_NOT_ALLOWED'),
                ('POST', '/api/package/client/account/login', 503, 'IDENTITY_PREVIEW_DISABLED'),
                ('GET', '/api/package/client/account/security', 503, 'IDENTITY_PREVIEW_DISABLED'),
                ('POST', '/api/package/client/account/security/password/change', 503, 'IDENTITY_PREVIEW_DISABLED'),
                ('POST', '/api/package/client/account/password/recovery/confirm', 503, 'IDENTITY_PREVIEW_DISABLED'),
                ('GET', '/api/package/flights/calendar', 503, 'FLIGHT_PREVIEW_DISABLED'),
                ('GET', '/api/package/storefront/flights', 503, 'FLIGHT_PREVIEW_DISABLED'),
                ('GET', '/api/package/primary-hotel?city=Makkah&stars=5', 503, 'HOTEL_PREVIEW_DISABLED'),
                ('GET', '/api/package/hotel/fixture/pricing-sources', 503, 'HOTEL_PREVIEW_DISABLED'),
                ('GET', '/api/package/hotel/fixture/room-categories', 503, 'HOTEL_PREVIEW_DISABLED'),
                ('POST', '/api/package/smart/plan', 503, 'PACKAGE_PREVIEW_DISABLED'),
                ('POST', '/api/package/storefront/quote', 503, 'PACKAGE_PREVIEW_DISABLED'),
                ('POST', '/api/package/flights/recommendations/resolve', 503, 'FLIGHT_PREVIEW_DISABLED'),
                ('GET', '/api/package/flights/detail?number=HY335&date=2026-11-12&origin=TAS&destination=JED&time=09:30', 200, None),
                ('GET', '/api/package/flights/recommendations?umrah_origin=TAS', 503, 'HOTELS_DB_NOT_CONFIGURED'),
            ]
            for method, path, expected, error in cases:
                status, headers, body = request(method, path)
                assert status == expected, (method, path, status, expected)
                assert headers.get('cache-control') == 'no-store'
                assert headers.get('x-kepler-environment') == 'preview'
                if method == 'HEAD':
                    assert not body
                else:
                    data = json.loads(body)
                    if error:
                        assert data['error'] == error
                    if path.startswith('/api/package/flights/detail?'):
                        assert data == {'detail':None,'reason':'not_configured'}
                    if path in ('/', '/__kepler/health'):
                        assert data['productionReady'] is False
            print(f'{len(cases)} local Worker HTTP cases passed')
        except BaseException:
            output.flush()
            print(log.read_text()[-12000:])
            raise
        finally:
            import signal
            try:
                os.killpg(proc.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            try:
                proc.wait(timeout=15)
            except subprocess.TimeoutExpired:
                os.killpg(proc.pid, signal.SIGKILL)
                proc.wait()


if __name__ == '__main__':
    main()
