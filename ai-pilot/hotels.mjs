// Read only through the client Worker. Never forward a device's headers, token,
// user text, URLs or cookies. The release label selects Rust, it grants no rights.
import { containsPrivateInput } from './companion.mjs';
const CLIENT_RELEASE = 'ios-rust-2.1';
const MAX_BYTES = 1024 * 1024;
const MAX_ROWS = 500; // src/hotel_http.rs::CATALOG
const SEGMENT = /^[a-zA-Z0-9_-][a-zA-Z0-9_.~-]{0,179}$/;
const UNSAFE_TEXT = /[\p{Cc}\p{Cs}\p{Bidi_Control}\u2028\u2029]/u;

function validSegment(value) {
  return typeof value === 'string' && SEGMENT.test(value) && !value.includes('..');
}

function normalizedText(value) {
  return value.normalize('NFKD').toLowerCase().replace(/\p{M}/gu, '')
    .replace(/[^\p{L}\p{N}]+/gu, ' ').trim();
}

function parameters(args) {
  const city = typeof args?.city === 'string' ? args.city.toLowerCase() : '';
  const query = args?.query ?? '';
  if ((city !== 'makkah' && city !== 'madinah') || typeof query !== 'string' ||
      Array.from(query).length > 100 || UNSAFE_TEXT.test(query) ||
      Object.keys(args).some(key => key !== 'city' && key !== 'query')) {
    throw new Error('invalid_hotel_search');
  }
  const needle = normalizedText(query);
  if (query.trim() && !needle) throw new Error('invalid_hotel_search');
  return { city: city === 'makkah' ? 'Makkah' : 'Madinah', needle };
}

function originFor(env) {
  const host = env?.KEPLER_HOST;
  if (typeof env?.KEPLER?.fetch !== 'function' || typeof host !== 'string' ||
      host.length > 253 || !host.split('.').every(label =>
        /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(label))) {
    throw new Error('hotel_binding_unavailable');
  }
  return 'https://' + host;
}

function project(row, city, origin) {
  if (!validSegment(row?.id) || row.id === 'team' || row.id === 'client' ||
      row.city !== city || row.status !== 'published' ||
      (row.lifecycleState != null && row.lifecycleState !== 'published') ||
      typeof row.name !== 'string' || !row.name.trim() || row.name.length > 240 ||
      UNSAFE_TEXT.test(row.name) || containsPrivateInput(row.name)) return null;

  const hotel = { id: row.id, name: row.name.trim(), city };
  if (Number.isInteger(row.stars) && row.stars >= 1 && row.stars <= 5) hotel.stars = row.stars;
  if (Number.isSafeInteger(row.reviewCount) && row.reviewCount > 0) {
    hotel.reviewCount = row.reviewCount;
    // HotelSummary does not include ratingScale. Never infer a denominator.
    if (Number.isFinite(row.rating) && row.rating > 0 && row.rating <= 10) hotel.rating = row.rating;
  }
  // Only accept the exact cover URL emitted by kepler_hotel::directory::hotel_summary.
  // The device reconstructs the origin from AppConfig, never from the model.
  const prefix = '/api/catalog/hotels/' + row.id + '/images/';
  if (typeof row.coverImageURL === 'string' && row.coverImageURL.startsWith(origin + prefix)) {
    const image = row.coverImageURL.slice(origin.length + prefix.length);
    if (validSegment(image)) hotel.coverPath = prefix + image;
  }
  return hotel;
}

async function readRows(response, signal) {
  if (response.status !== 200 || response.redirected ||
      response.headers.get('x-iumrah-api') !== CLIENT_RELEASE ||
      response.headers.get('content-type')?.split(';')[0].trim().toLowerCase() !== 'application/json' ||
      Number(response.headers.get('content-length')) > MAX_BYTES || !response.body) {
    await response.body?.cancel();
    throw new Error('hotel_catalog_unavailable');
  }
  const reader = response.body.getReader();
  const cancel = () => { reader.cancel().catch(() => {}); };
  signal.addEventListener('abort', cancel, { once: true });
  try {
    const decoder = new TextDecoder('utf-8', { fatal: true });
    let bytes = 0;
    let body = '';
    while (true) {
      const { value, done } = await reader.read();
      if (done) break;
      bytes += value.byteLength;
      if (bytes > MAX_BYTES) throw new Error('hotel_catalog_size');
      body += decoder.decode(value, { stream: true });
    }
    const payload = JSON.parse(body + decoder.decode());
    if (!Array.isArray(payload?.hotels) || payload.hotels.length > MAX_ROWS || payload.ok === false) {
      throw new Error('hotel_catalog_shape');
    }
    return payload.hotels;
  } catch (error) {
    cancel();
    throw error;
  } finally {
    signal.removeEventListener('abort', cancel);
    reader.releaseLock();
  }
}

// A service binding may outlive its caller. Stop waiting even if its runtime
// does not yet propagate Request.signal, and discard any late response body.
async function fetchCatalog(binding, request, signal) {
  let interrupt;
  const cancelled = new Promise((_, reject) => {
    interrupt = () => reject(new Error('cancelled'));
    signal.addEventListener('abort', interrupt, { once: true });
  });
  try {
    const read = Promise.resolve(binding.fetch(request)).then(response => {
      if (signal.aborted) {
        response.body?.cancel().catch(() => {});
        throw new Error('cancelled');
      }
      return readRows(response, signal);
    });
    return await Promise.race([read, cancelled]);
  } finally {
    signal.removeEventListener('abort', interrupt);
  }
}

export async function searchHotels(env, args, signal) {
  const { city, needle } = parameters(args);
  const origin = originFor(env);
  const controller = new AbortController();
  const stop = () => controller.abort();
  if (signal?.aborted) throw new DOMException('Cancelled', 'AbortError');
  signal?.addEventListener('abort', stop, { once: true });
  const timer = setTimeout(stop, 8000);
  try {
    const request = new Request(origin + '/api/catalog/hotels?city=' + city, {
      method: 'GET',
      headers: { Accept: 'application/json', 'X-Iumrah-Client': CLIENT_RELEASE },
      redirect: 'manual',
      signal: controller.signal,
    });
    const rows = await fetchCatalog(env.KEPLER, request, controller.signal);
    if (controller.signal.aborted) throw new Error('cancelled');
    const hotels = new Map();
    for (const row of rows) {
      const hotel = project(row, city, origin);
      if (!hotel || hotels.has(hotel.id)) continue;
      hotels.set(hotel.id, hotel);
    }
    // Treat a wholly incompatible response as a failed lookup, never as evidence
    // that a city has no hotels. Preserve the native catalog order otherwise.
    if (rows.length && !hotels.size) throw new Error('hotel_catalog_incompatible');
    return Array.from(hotels.values())
      .filter(hotel => !needle || normalizedText(hotel.name).includes(needle))
      .slice(0, 3);
  } catch {
    if (signal?.aborted) throw new DOMException('Cancelled', 'AbortError');
    throw new Error('hotel_catalog_unavailable');
  } finally {
    clearTimeout(timer);
    signal?.removeEventListener('abort', stop);
  }
}
