#!/usr/bin/env python3
"""Black-box HTTP smoke tests against local workerd. Never a production URL."""
import json
import tempfile
import urllib.request
from pathlib import Path
from local_runtime import local_env, open_local, free_port, local_worker

ROOT = Path(__file__).resolve().parents[1]
BASE = None


def request(method, path):
    req = urllib.request.Request(BASE + path, method=method)
    with open_local(req, timeout=3) as response:
        return response.status, response.headers, response.read()


def main():
    global BASE
    with tempfile.TemporaryDirectory(prefix='kepler-smoke-') as directory:
        tmp = Path(directory)
        with tempfile.NamedTemporaryFile(mode='w', prefix='.kepler-smoke-', suffix='.json', dir=ROOT) as config:
            settings = json.loads((ROOT / 'wrangler.json').read_text())
            settings.pop('build', None)
            json.dump(settings, config)
            config.flush()
            port = free_port()
            with local_worker(ROOT, config.name, tmp / 'state', local_env(tmp), port, tmp / 'worker.log') as base:
                BASE = base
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
                    ('POST', '/api/package/client/account/apple/sign-in', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/google/sign-in', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/account/login', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('GET', '/api/account/public-card', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/login', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/auth/staff/login', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/auth/staff/recovery/start', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/auth/staff/recovery/confirm', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('GET', '/api/package/public/id/00123456', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/booking/IUM-2026-AB23456/share', 503, 'SHARING_UNAVAILABLE'),
                    ('GET', '/api/package/shares/'+'A'*43, 503, 'SHARING_UNAVAILABLE'),
                    ('POST', '/api/package/client/account/register/email/start', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/register/email/confirm', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/register/sms/start', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/register/sms/confirm', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/booking-session', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('GET', '/api/package/client/account/phone/status', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/phone/start', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/phone/confirm', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/activate', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/activate/email/start', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/activate/email/confirm', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/activate/sms/start', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/activate/sms/confirm', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/security/recovery/start', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/security/recovery/confirm', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/login/email/start', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/login/email/confirm', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/login/sms/start', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/login/sms/confirm', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('GET', '/api/package/client/account/security', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/security/register', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('GET', '/api/package/flights/data', 503, 'TRAVELPAYOUTS_API_TOKEN is not configured'),
                    ('POST', '/api/package/client/account/security/password/change', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/password/recovery/confirm', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('GET', '/api/package/client/account/public-card', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/apple/unlink', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/email/start', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/email/confirm', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/security/phone/start', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('POST', '/api/package/client/account/security/phone/confirm', 503, 'IDENTITY_PREVIEW_DISABLED'),
                    ('GET', '/v1/public/flights', 503, 'FLIGHT_PREVIEW_DISABLED'),
                    ('GET', '/api/flight-hub/v1/public/itineraries', 503, 'FLIGHT_PREVIEW_DISABLED'),
                    ('GET', '/v1/public/price-history', 503, 'FLIGHT_PREVIEW_DISABLED'),
                    ('POST', '/api/package/flights/search', 503, 'FLIGHT_PROVIDER_NOT_CONFIGURED'),
                    ('GET', '/api/package/flights/calendar', 503, 'FLIGHT_PREVIEW_DISABLED'),
                    ('GET', '/api/package/storefront/flights', 503, 'FLIGHT_PREVIEW_DISABLED'),
                    ('GET', '/api/package/primary-hotel?city=Makkah&stars=5', 503, 'HOTEL_PREVIEW_DISABLED'),
                    ('GET', '/api/package/hotel/fixture/pricing-sources', 503, 'HOTEL_PREVIEW_DISABLED'),
                    ('GET', '/api/package/hotel/fixture/room-categories', 503, 'HOTEL_PREVIEW_DISABLED'),
                    ('POST', '/api/package/smart/plan', 503, 'PACKAGE_PREVIEW_DISABLED'),
                    ('POST', '/api/package/storefront/quote', 503, 'PACKAGE_PREVIEW_DISABLED'),
                    ('POST', '/api/package/quote', 503, 'PACKAGE_PREVIEW_DISABLED'),
                    ('POST', '/api/package/quote/commit/IUM-2026-ABCDEFG', 503, 'PACKAGE_PREVIEW_DISABLED'),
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


if __name__ == '__main__':
    main()
