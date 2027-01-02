// Mobile transport boundary. Only synthetic pilot bindings are visible to Rust.
// No web fallback, provider credentials, scheduled handler or operations API.
import {readInventory} from './inventory.mjs'
const origin = 'https://kepler-pilot.iumrah.app';
const release = 'ios-rust-2.1';
const id = /^[A-Za-z0-9_-][A-Za-z0-9_.~-]{0,179}$/;
const booking = /^IUM-\d{4}-[A-Z2-9]{7}$/;
const safe = s => typeof s === 'string' && id.test(s) && !s.includes('..');
const reject = status => Response.json({ ok: false, error: 'PILOT_UNAVAILABLE' }, {
  status, headers: { 'cache-control': 'private, no-store' },
});

function permits(url, expected) {
  const path = url.pathname;
  const query = url.searchParams;
  const args = Array.from(query.keys());
  const empty = args.length === 0;
  if (path === '/api/catalog/hotels') {
    return args.length === 1 && ['Makkah', 'Madinah'].includes(query.get('city')) ? 'catalog' : null;
  }
  if (path === '/api/package/flights/detail') {
    const names = ['number', 'date', 'time', 'origin', 'destination'];
    return args.length === names.length && names.every(k => query.has(k)) ? 'flight' : null;
  }
  const [root, api, area, name, a, b, c, d, ...rest] = path.split('/');
  if (root || api !== 'api' || rest.length) return null;
  if (area === 'package' && name === 'hotel' && safe(a) && b === 'room-categories' && c == null && empty) {
    return 'catalog';
  }
  if (area === 'catalog' && name === 'hotels' && a !== 'client') {
    if (!safe(a) || d != null) return null;
    if (a === 'team') return b == null && empty ? 'catalog' : null;
    if (empty && (b == null || (b === 'images' && safe(c)))) return 'catalog';
  }
  // Trip access is disarmed until a specific synthetic booking is selected.
  if (typeof expected !== 'string' || !booking.test(expected)) return null;
  if (path === '/api/bookings/' + expected && empty) return 'guest';
  if (area !== 'catalog' || name !== 'hotels' || a !== 'client' || c !== expected) return null;
  if (b === 'trips' && ((d == null && empty) || (d === 'itinerary' &&
      (empty || (args.length === 1 && query.has('lang')))))) return 'guest';
  if (b === 'chats' && d === 'messages' && args.every(k => ['after','scope','unread'].includes(k))) return 'guest';
  return null;
}

// Trusted service binding. There are no public routes for this Worker.
// Never proxy client auth, contact data, tokens or a live database binding.
async function checkout(Client, req, url, env, ctx) {
  if (req.method !== 'POST' || req.headers.get('x-iumrah-service') !== 'booking-1' || url.search || url.hash || url.username || url.password ||
      !/^\/booking\/v1\/(prepare|commit|recover)$/.test(url.pathname) ||
      ['origin', 'sec-fetch-site', 'authorization', 'cookie', 'x-family-session', 'x-pilot-subject',
        'x-booking-token', 'x-iumrah-client'].some(k => req.headers.has(k)) ||
      req.headers.get('content-type')?.split(';')[0].trim().toLowerCase() !== 'application/json') {
    return reject(404);
  }
  if (!env.PILOT_BOOKINGS_DB || !env.PILOT_HOTELS_DB ||
      !/^[a-zA-Z0-9_-]{43}$/.test(env.PILOT_QUOTE_SEAL_KEY || '')) return reject(503);
  const bindings = { HOTELS_DB: env.PILOT_HOTELS_DB, BOOKINGS_DB: env.PILOT_BOOKINGS_DB,
    PACKAGE_QUOTE_SEAL_KEY: env.PILOT_QUOTE_SEAL_KEY };
  try {
    if (Number(req.headers.get('content-length')) > 32768) return reject(413);
    const bytes = await req.arrayBuffer();
    if (bytes.byteLength > 32768) return reject(413);
    const request = new Request(req.url, { method: 'POST', body: bytes, redirect: 'manual',
      headers: { 'content-type': 'application/json' }, signal: req.signal });
    const result = await new Client(ctx, bindings).fetch(request);
    if (![200, 400, 404, 409, 410, 503].includes(result.status) || result.redirected ||
        !result.headers.get('content-type')?.startsWith('application/json')) {
      await result.body?.cancel();
      return reject(503);
    }
    return new Response(result.body, { status: result.status, headers: {
      'cache-control': 'private, no-store', 'content-type': 'application/json', 'x-content-type-options': 'nosniff',
    } });
  } catch { return reject(503); }
}

export function makeRouter(Client) {
  return {
    async fetch(req, env, ctx) {
      const url = new URL(req.url);
      if (url.origin === 'https://kepler-internal.invalid') {
        return url.pathname.startsWith('/booking/') ? checkout(Client, req, url, env, ctx) : readInventory(req, env);
      }
      if (req.method !== 'GET' || url.origin !== origin || url.username || url.password ||
          url.hash || req.url.length > 8192 || req.headers.get('x-iumrah-client') !== release ||
          ['origin','sec-fetch-site','authorization','x-family-session'].some(k => req.headers.has(k))) {
        return reject(404);
      }
      const subject = req.headers.get('x-pilot-subject');
      if (subject != null && !/^[a-f0-9]{64}$/.test(subject)) return reject(403);
      const candidate = url.pathname.match(/^\/api\/(?:bookings|catalog\/hotels\/client\/trips)\/([^/]+)(?:\/itinerary)?$/)?.[1];
      const scoped = !!subject && !!candidate && candidate !== env.PILOT_BOOKING_ID;
      const expected = scoped ? candidate : env.PILOT_BOOKING_ID;
      const route = permits(url, expected);
      if (!route) return reject(404);
      const headers = new Headers({ 'x-iumrah-client': release });
      const bindings = { KEPLER_CLIENT_MODE: 'rust-v1', KEPLER_CLIENT_HOST: url.hostname };
      if (route === 'flight') {
        if (!env.PILOT_FLIGHTS_DB) return reject(503);
        bindings.FLIGHTS_DB = env.PILOT_FLIGHTS_DB;
      } else {
        if (!env.PILOT_HOTELS_DB) return reject(503);
        bindings.HOTELS_DB = env.PILOT_HOTELS_DB;
        if (route === 'guest') {
          const token = req.headers.get('x-booking-token') || '';
          if (!(scoped ? /^[a-f0-9]{64}$/ : /^[A-Za-z0-9_-]{43}$/).test(token)) return reject(403);
          if (!env.PILOT_BOOKINGS_DB) return reject(503);
          headers.set('x-booking-token', token);
          bindings.PILOT_BOOKING_ID = expected;
          if (scoped) bindings.PILOT_SUBJECT = subject;
          bindings.BOOKINGS_DB = env.PILOT_BOOKINGS_DB;
        } else if (url.pathname.includes('/images/')) {
          if (!env.PILOT_HOTELS_MEDIA) return reject(503);
          bindings.HOTELS_MEDIA = env.PILOT_HOTELS_MEDIA;
        }
      }
      try {
        const request = new Request(req.url, { headers, redirect: 'manual', signal: req.signal });
        const result = await new Client(ctx, bindings).fetch(request);
        if (result.redirected || result.status >= 300 && result.status < 400) {
          await result.body?.cancel();
          return reject(502);
        }
        const headersOut = new Headers({
          'x-iumrah-api': release, 'cache-control': 'private, no-store',
          'x-content-type-options': 'nosniff', 'x-robots-tag': 'noindex, nofollow',
          'content-type': result.headers.get('content-type') || 'application/octet-stream',
        });
        return new Response(result.body, { status: result.status, headers: headersOut });
      } catch {
        return reject(503);
      }
    },
  };
}
