import assert from 'node:assert/strict';
import { test } from 'node:test';
import { makeRouter } from './router.mjs';
import { searchHotels } from '../hotels.mjs';

const tag = 'ios-rust-2.1';
const host = 'kepler-pilot.iumrah.app';
const url = 'https://' + host;
const id = 'IUM-2099-ABCDEFG';
const token = 'a'.repeat(43);
const env = {
  PILOT_BOOKING_ID: id, PILOT_HOTELS_DB: {}, PILOT_BOOKINGS_DB: {}, PILOT_FLIGHTS_DB: {}, PILOT_HOTELS_MEDIA: {},
  HOTELS_DB: 'production', IUMRAH_SESSION_SECRET: 'not-allowed', REAL_KEY: 'not-allowed',
};
const route = (path, headers = {}, method = 'GET') => new Request(new URL(path, url), {
  method, headers: { 'x-iumrah-client': tag, ...headers },
});

function run(result = () => Response.json({ ok: true })) {
  const log = [];
  const router = makeRouter(class {
    constructor(ctx, bindings) { this.bindings = bindings; }
    async fetch(req) {
      log.push({ req, bindings: this.bindings });
      return result(req);
    }
  });
  return { log, fetch: (req, overrides) => router.fetch(req, { ...env, ...overrides }, {}) };
}

test('catalog adapter traverses pilot router with the minimum native binding set', async () => {
  const service = run(() => Response.json({ hotels: [
    { id: 'pilot-wadi', name: 'Demo · Wadi', city: 'Makkah', status: 'published' },
  ] }));
  const rows = await searchHotels({ KEPLER: service, KEPLER_HOST: host }, { city: 'Makkah', query: 'wadi' });
  assert.deepEqual(rows, [{ id: 'pilot-wadi', name: 'Demo · Wadi', city: 'Makkah' }]);
  assert.deepEqual(service.log[0].bindings, {
    KEPLER_CLIENT_HOST: host, KEPLER_CLIENT_MODE: 'rust-v1', HOTELS_DB: env.PILOT_HOTELS_DB,
  });
  assert.equal(service.log[0].req.redirect, 'manual');
});

test('read-only mobile routes never use legacy credentials or public defaults', async () => {
  const service = run();
  for (const path of ['/api/catalog/hotels?city=Madinah', '/api/catalog/hotels/pilot-wadi',
    '/api/catalog/hotels/team', '/api/package/hotel/pilot-wadi/room-categories',
    '/api/catalog/hotels/pilot-wadi/images/cover-1.jpg',
    '/api/package/flights/detail?number=HY335&date=2027-01-01&time=13%3A00&origin=TAS&destination=JED']) {
    const r = await service.fetch(route(path, { Cookie: 'secret', 'X-Booking-Token': token }));
    assert.equal(r.status, 200);
    assert.equal(r.headers.get('x-iumrah-api'), tag);
    assert.equal(r.headers.get('cache-control'), 'private, no-store');
    const { req, bindings } = service.log.at(-1);
    assert.deepEqual(Object.fromEntries(req.headers), { 'x-iumrah-client': tag });
    assert.equal(Object.hasOwn(bindings, 'HOTELS_MEDIA'), path.includes('/images/'));
    assert.equal(Object.hasOwn(bindings, 'FLIGHTS_DB'), path.includes('/flights/'));
    assert.equal(Object.hasOwn(bindings, 'BOOKINGS_DB'), false);
    assert.equal(Object.hasOwn(bindings, 'IUMRAH_SESSION_SECRET'), false);
  }
  const denied = await service.fetch(route('/api/catalog/hotels?city=Makkah'), { PILOT_HOTELS_DB: null });
  assert.equal(denied.status, 503);
});

test('guest routes require a scoped id and proof, pass only the proof to Kepler', async () => {
  const service = run();
  for (const path of ['/api/bookings/' + id, '/api/catalog/hotels/client/trips/' + id,
    '/api/catalog/hotels/client/trips/' + id + '/itinerary?lang=ru',
    '/api/catalog/hotels/client/chats/' + id + '/messages?after=&unread=x']) {
    assert.equal((await service.fetch(route(path))).status, 403);
    assert.equal((await service.fetch(route(path, { 'x-booking-token': token + 'a' }))).status, 403);
    const request = route(path, { 'x-booking-token': token, 'cookie': 'session=secret' });
    assert.equal((await service.fetch(request, { PILOT_BOOKING_ID: 'IUM-2099-ZZZZZZZ' })).status, 404);
    assert.equal((await service.fetch(request)).status, 200);
    const { req, bindings } = service.log.at(-1);
    assert.deepEqual(Object.fromEntries(req.headers), { 'x-iumrah-client': tag, 'x-booking-token': token });
    assert.equal(bindings.BOOKINGS_DB, env.PILOT_BOOKINGS_DB);
    assert.equal(bindings.PILOT_BOOKING_ID, id);
    assert.equal(Object.hasOwn(bindings, 'HOTELS_MEDIA'), false);
  }
  assert.equal(service.log.length, 4);
});

test('blocks writes, private data, provider calls, alternate origins and ambiguous routes before Rust', async () => {
  const service = run();
  const catalog = '/api/catalog/hotels?city=Makkah';
  const client = '/api/catalog/hotels/client/';
  const paths = ['https://iumrah-backend.helloiumrah.workers.dev' + catalog, 'http://' + host + catalog,
    'https://' + host + ':8443' + catalog, '/api/catalog/hotels?city=Mecca&city=Makkah',
    '/api/catalog/hotels/pilot-wadi/images/a%2fb', '/api/catalog/hotels/pilot-wadi/images/a/extra',
    '/api/catalog/hotels/client', '/api/catalog/hotels/team/id/photo',
    '/api/admin/hotels', '/api/package/flights/search', '/api/package/quote', '/api/package/nuitee/rates',
    '/api/bookings', client + 'trips/' + id + '/sync', client + 'trips/' + id + '/checkout',
    client + 'trips/' + id + '/security', client + 'chats/' + id + '/attachments',
    client + 'chats/' + id + '/read', client + 'trips/' + id + '/receipt',
    '/api/package/flights/detail?number=HY335&date=2027-01-01&time=&origin=TAS&origin=JED'];
  for (const path of paths) assert.equal((await service.fetch(route(path))).status, 404, path);
  for (const method of ['POST', 'PUT', 'PATCH', 'DELETE', 'OPTIONS']) {
    assert.equal((await service.fetch(route(catalog, {}, method))).status, 404);
  }
  for (const bad of [{ 'x-iumrah-client': 'unknown' }, { Origin: 'https://external.invalid' },
    { 'sec-fetch-site': 'cross-site' }, { Authorization: 'Bearer invalid' }, { 'x-family-session': token }]) {
    assert.equal((await service.fetch(route(catalog, bad))).status, 404);
  }
  assert.equal(service.log.length, 0);
});

test('rejects redirects and sanitizes runtime errors', async () => {
  const request = route('/api/catalog/hotels?city=Makkah');
  const redirect = await run(() => Response.redirect('https://other.invalid')).fetch(request);
  assert.equal(redirect.status, 502);
  assert.equal(redirect.headers.has('Location'), false);
  const failed = await run(() => { throw Error('sensitive'); }).fetch(request);
  assert.equal(failed.status, 503);
  assert.ok(!(await failed.text()).includes('sensitive'));
});

test('checkout requires private service, pilot storage, explicit route and a dedicated secret', async () => {
  const service = run();
  const privateURL = 'https://kepler-internal.invalid/booking/v1/';
  const headers = { 'content-type':'application/json', 'x-iumrah-service':'booking-1' };
  const bindings = { PILOT_QUOTE_SEAL_KEY: token };
  const submit = (url, custom = {}, body = '{}') => new Request(url, {
    method:'POST', headers:{ ...headers, ...custom }, body,
  });
  for (const op of ['prepare', 'commit', 'recover']) {
    assert.equal((await service.fetch(submit(privateURL + op), bindings)).status, 200);
    const { req, bindings: received } = service.log.at(-1);
    assert.deepEqual(received, { HOTELS_DB: env.PILOT_HOTELS_DB, BOOKINGS_DB: env.PILOT_BOOKINGS_DB,
      PACKAGE_QUOTE_SEAL_KEY: token });
    assert.equal(req.method, 'POST');
    assert.deepEqual(Object.fromEntries(req.headers), { 'content-type': 'application/json' });
    assert.equal(await req.text(), '{}');
  }
  for (const attempt of [
    submit(url + '/booking/v1/commit'), submit(privateURL + 'commit?x=1'),
    submit(privateURL + 'cancel'), submit(privateURL + 'commit', { 'x-iumrah-service':'travel-1' }),
    submit(privateURL + 'prepare', { 'x-iumrah-client':tag }),
    submit(privateURL + 'commit', { 'x-pilot-subject':'f'.repeat(64) }),
    submit(privateURL + 'commit', { 'authorization':'Bearer '+token }),
    submit(privateURL + 'commit', { 'origin':url }), submit(privateURL + 'commit', { 'cookie': 'x' }),
    submit(privateURL + 'commit', { 'content-type':'text/plain' }),
  ]) assert.equal((await service.fetch(attempt, bindings)).status, 404);
  for (const overrides of [{}, {...bindings, PILOT_BOOKINGS_DB:null}, {...bindings,PILOT_HOTELS_DB:null}]) {
    assert.equal((await service.fetch(submit(privateURL + 'prepare'), overrides)).status, 503);
  }
  assert.equal((await service.fetch(submit(privateURL + 'prepare', {}, 'a'.repeat(33000)), bindings)).status, 413);
  assert.equal(service.log.length, 3);
});

test('dynamic guest receipts are scoped to private subject, kept separate from the static pilot token', async () => {
  const service = run();
  const reference = 'IUM-2099-ZYXWVUT';
  const proof = 'a'.repeat(64);
  const subject = 'b'.repeat(64);
  const headers = { 'x-booking-token':proof, 'x-pilot-subject':subject };
  const path = '/api/bookings/' + reference;
  assert.equal((await service.fetch(route(path, headers))).status, 200);
  const { req, bindings } = service.log.at(-1);
  assert.equal(bindings.PILOT_BOOKING_ID, reference);
  assert.equal(bindings.PILOT_SUBJECT, subject);
  assert.equal(req.headers.has('x-pilot-subject'), false);
  assert.equal((await service.fetch(route(path, { 'x-booking-token':proof }))).status, 404);
  assert.equal((await service.fetch(route(path, { ...headers, 'x-booking-token':token }))).status, 403);
  assert.equal((await service.fetch(route('/api/bookings/' + id, headers))).status, 403);
  assert.equal((await service.fetch(route('/api/catalog/hotels/client/chats/' + reference + '/messages', headers))).status, 404);
  assert.equal(service.log.length, 1);
});
