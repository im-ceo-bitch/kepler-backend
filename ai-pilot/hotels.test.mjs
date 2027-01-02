import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';
import { searchHotels } from './hotels.mjs';

const host = 'kepler-pilot.iumrah.app';
const headers = { 'x-iumrah-api': 'ios-rust-2.1', 'content-type': 'application/json; charset=utf-8' };
const row = (id, extras = {}) => ({
  id, name: 'Garden ' + id, city: 'Makkah', status: 'published',
  lifecycleState: 'published', ...extras,
});
const args = { city: 'Makkah', query: null };
const binding = fetch => ({ KEPLER_HOST: host, KEPLER: { fetch } });
const catalog = hotels => binding(() => Response.json({ hotels }, { headers }));
const unavailable = { message: 'hotel_catalog_unavailable' };

test('routes to Rust through the existing Kepler mobile dispatcher without personal headers', async () => {
  // Exercise the real route selector offline, replacing only its Worker imports.
  const release = await readFile(new URL('../deploy/kepler-client-release.mjs', import.meta.url), 'utf8');
  const imports = [
    'const common = { fetch() { throw Error("legacy route used") } };',
    'class client { async fetch(req) {',
    'return Response.json({ hotels: [{ id: "abc", name: "Garden", city: "Makkah", status: "published" }] });',
    '} }',
  ].join('\n');
  const source = imports + '\n' + release.slice(release.indexOf('const host ='));
  const { default: router } = await import('data:text/javascript;base64,' + Buffer.from(source).toString('base64'));
  const native = { HOTELS_DB: {}, BOOKINGS_DB: {}, FLIGHTS_DB: {}, IUMRAH_SESSION_SECRET: true, PACKAGE_QUOTE_SEAL_KEY: true };
  const env = binding(req => {
    assert.equal(req.method, 'GET');
    assert.equal(req.redirect, 'manual');
    assert.equal(req.url, 'https://' + host + '/api/catalog/hotels?city=Makkah');
    assert.deepEqual(Object.fromEntries(req.headers), { accept: 'application/json', 'x-iumrah-client': 'ios-rust-2.1' });
    // Existing production router has a fixed host. Simulate a separate release
    // using the same request, without any network, credentials or live binding.
    const dispatch = new Request(req.url.replace(host, 'iumrah-backend.helloiumrah.workers.dev'), req);
    return router.fetch(dispatch, native, {});
  });
  assert.deepEqual(await searchHotels(env, { city: 'makkah', query: 'GARden' }), [
    { id: 'abc', name: 'Garden', city: 'Makkah' },
  ]);
});

test('projects only approved fields, drops pricing and private data, deduplicates, caps at three', async () => {
  const coverPath = '/api/catalog/hotels/a_1/images/cover-1.jpg';
  const env = catalog([
    row('draft', { status: 'draft' }), row('foreign', { city: 'Madinah' }),
    row('archived', { lifecycleState: 'archived' }), row('first', { name: '   ' }),
    row('a_1', { name: ' Garden ', stars: 5, rating: 8.7, reviewCount: 121,
      price: { nightlyUSD: 234 }, sourceURL: 'https://other.example', secret: 'private',
      coverImageURL: 'https://' + host + coverPath }),
    row('a_1', { name: 'Duplicate' }),
    row('b', { stars: 6, rating: 9, reviewCount: -1 }),
    row('c', { stars: '4', rating: '8', reviewCount: '50' }), row('d'),
  ]);
  assert.deepEqual(await searchHotels(env, args), [
    { id: 'a_1', city: 'Makkah', name: 'Garden', stars: 5, rating: 8.7, reviewCount: 121, coverPath },
    { id: 'b', city: 'Makkah', name: 'Garden b' },
    { id: 'c', city: 'Makkah', name: 'Garden c' },
  ]);
});

test('filters a Unicode hotel name before applying the limit, never sends it upstream', async () => {
  const results = await searchHotels(binding(req => {
    assert.equal(req.url, 'https://' + host + '/api/catalog/hotels?city=Madinah');
    const record = (id, name) => row(id, { city: 'Madinah', name });
    return Response.json({ hotels: [
      record('a', 'a'), record('b', 'b'), record('c', 'c'), record('d', 'فُنْدُقُ النُّور'),
    ] }, { headers });
  }), { city: 'madinah', query: 'فندق النور' });
  assert.deepEqual(results.map(h => h.id), ['d']);
  assert.deepEqual(await searchHotels(catalog([]), args), []);
  assert.deepEqual(await searchHotels(catalog([row('a')]), { city: 'Makkah', query: 'unknown' }), []);
});

test('rejects unexpected arguments and malformed binding before any read', async () => {
  let calls = 0;
  const env = binding(() => { calls++; });
  for (const invalid of [null, {}, { city: 'Jeddah' }, { city: 'Makkah&other=true' },
    { ...args, url: 'https://example.com' }, { ...args, query: false },
    { ...args, query: 'x'.repeat(101) }, { ...args, query: '\n' }, { ...args, query: '.*' }]) {
    await assert.rejects(searchHotels(env, invalid), { message: 'invalid_hotel_search' });
  }
  for (const bad of [null, '', 'domain/path', 'https://example.com', 'a@b', 'a:443', 'a#b', 'a..b']) {
    await assert.rejects(searchHotels({ ...env, KEPLER_HOST: bad }, args), { message: 'hotel_binding_unavailable' });
  }
  await assert.rejects(searchHotels({}, args), { message: 'hotel_binding_unavailable' });
  assert.equal(calls, 0);
});

test('keeps image paths tied to the same host, hotel and a single safe media segment', async () => {
  const prefix = 'https://' + host + '/api/catalog/hotels/a/images/';
  for (const coverImageURL of [
    prefix.replace(host, 'evil.example') + 'b', prefix.replace('/a/', '/x/') + 'b',
    prefix + 'a/../b', prefix + '..', prefix + 'a%2Fb', prefix + 'a?token=x',
    prefix + 'a#x', prefix + 'x/y', 'file:///tmp/image.png', '//other.example', null,
  ]) {
    const [hotel] = await searchHotels(catalog([row('a', { coverImageURL })]), args);
    assert.ok(!('coverPath' in hotel));
  }
});

test('blocks unsafe ids and misleading names, reports incompatible catalogs distinctly from no matches', async () => {
  for (const id of [null, 12, '', 'team', 'client', '../x', 'x..y', 'x/y', 'x%2fy', 'x?y', 'x#y', 'x'.repeat(181), 'x\\y']) {
    await assert.rejects(searchHotels(catalog([row(id)]), args), unavailable);
  }
  for (const name of ['   ', 'a\u202Etxt', 'a\nb', 'x'.repeat(241)]) {
    await assert.rejects(searchHotels(catalog([row('a', { name })]), args), unavailable);
  }
});

test('never accepts a redirect, legacy response, malformed JSON, error, or unbounded catalog', async () => {
  for (const reply of [
    () => new Response(null, { status: 302, headers: { location: 'https://other.example' } }),
    () => Response.json({ hotels: [] }),
    () => Response.json({ hotels: [] }, { status: 503, headers }),
    () => Response.json({ hotels: [] }, { headers: { ...headers, 'x-iumrah-api': 'other' } }),
    () => new Response('{"hotels":[]}', { headers: { ...headers, 'content-type': 'text/html' } }),
    () => Response.json({ hotels: [] }, { headers: { ...headers, 'content-length': String(2 ** 21) } }),
    () => Response.json({ ok: false, hotels: [] }, { headers }),
    () => Response.json({ hotels: {} }, { headers }),
    () => Response.json({ hotels: Array(501).fill(row('abc')) }, { headers }),
    () => new Response('{', { headers }),
    () => new Response(new Uint8Array([0xff]), { headers }),
    () => { throw new Error('do not forward private upstream details'); },
  ]) await assert.rejects(searchHotels(binding(reply), args), unavailable);
});

test('cancels a streaming response above 1 MiB without a Content-Length header', async () => {
  let cancelled = false;
  const stream = new ReadableStream({
    pull(controller) { controller.enqueue(new Uint8Array(65536)); },
    cancel() { cancelled = true; },
  });
  await assert.rejects(searchHotels(binding(() => new Response(stream, { headers })), args), unavailable);
  assert.equal(cancelled, true);
});

test('cancellation stops an in-flight read and never starts a pre-cancelled lookup', async () => {
  const ctrl = new AbortController();
  let cancelled = false;
  let calls = 0;
  const env = binding(() => {
    calls++;
    return new Response(new ReadableStream({
      start(controller) { controller.enqueue(new TextEncoder().encode('{"hotels":[')); },
      cancel() { cancelled = true; },
    }), { headers });
  });
  const result = searchHotels(env, args, ctrl.signal);
  await new Promise(resolve => setImmediate(resolve));
  ctrl.abort();
  await assert.rejects(result, { name: 'AbortError' });
  await assert.rejects(searchHotels(env, args, ctrl.signal), { name: 'AbortError' });
  assert.equal(cancelled, true);
  assert.equal(calls, 1);
});

test('stops waiting when the binding ignores the signal and disposes its late body', async () => {
  const ctrl = new AbortController();
  let release;
  let cancelled = false;
  const stuck = new Promise(resolve => { release = resolve; });
  const result = searchHotels(binding(() => stuck), args, ctrl.signal);
  ctrl.abort();
  await assert.rejects(result, { name: 'AbortError' });
  release(new Response(new ReadableStream({ cancel() { cancelled = true; } }), { headers }));
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(cancelled, true);
});

test('a contact or pairing code embedded in a published name cannot reach the summary', async () => {
  const data = [row('a', {name:'Hotel • manager@example.test'}),
    row('b', {name:'Text +998 90 123-45-67'}), row('c',{name:'ABCD-EFGH-JKLM'}), row('d')];
  assert.deepEqual((await searchHotels(catalog(data), args)).map(h => h.id), ['d']);
  await assert.rejects(searchHotels(catalog(data.slice(0,3)),args),unavailable);
});
