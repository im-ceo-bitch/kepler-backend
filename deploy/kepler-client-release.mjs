// iumrah-client-release-v2.1
import common from './kepler-business-release.mjs';
import client from './kepler-client/index.js';
export { compose, HotelImportWorkflow } from './kepler-business-release.mjs';

const host = 'iumrah-backend.helloiumrah.workers.dev';
const label = 'ios-rust-2.1';
const readiness = '/__kepler/customer/health';
const patterns = [
  "POST /api/package/family/invitations",
  "GET /api/airports",
  "POST /api/bookings",
  "GET /api/bookings/{id}",
  "GET /api/catalog/hotels",
  "POST /api/catalog/hotels/client/account/link-booking",
  "POST /api/catalog/hotels/client/account/logout",
  "DELETE /api/catalog/hotels/client/account/profile",
  "PUT /api/catalog/hotels/client/account/profile",
  "GET /api/catalog/hotels/client/account/session",
  "DELETE /api/catalog/hotels/client/bookings/{id}",
  "POST /api/catalog/hotels/client/bookings/{id}/cancel-request",
  "GET /api/catalog/hotels/client/bookings/{id}/refund-preview",
  "POST /api/catalog/hotels/client/chats/{id}/attachments",
  "GET /api/catalog/hotels/client/chats/{id}/media/{id}",
  "GET /api/catalog/hotels/client/chats/{id}/messages",
  "POST /api/catalog/hotels/client/chats/{id}/messages",
  "POST /api/catalog/hotels/client/chats/{id}/read",
  "POST /api/catalog/hotels/client/notifications/devices",
  "GET /api/catalog/hotels/client/notifications/feed",
  "POST /api/catalog/hotels/client/notifications/feed/{id}/read",
  "POST /api/catalog/hotels/client/notifications/test",
  "POST /api/catalog/hotels/client/push/devices",
  "GET /api/catalog/hotels/client/trips",
  "GET /api/catalog/hotels/client/trips/{id}",
  "GET /api/catalog/hotels/client/trips/{id}/checkout",
  "POST /api/catalog/hotels/client/trips/{id}/feedback",
  "GET /api/catalog/hotels/client/trips/{id}/itinerary",
  "POST /api/catalog/hotels/client/trips/{id}/receipt",
  "GET /api/catalog/hotels/client/trips/{id}/security",
  "PUT /api/catalog/hotels/client/trips/{id}/security",
  "POST /api/catalog/hotels/client/trips/{id}/security/passport",
  "POST /api/catalog/hotels/client/trips/{id}/sync",
  "PUT /api/catalog/hotels/client/trips/{id}/travelers/{position}",
  "POST /api/catalog/hotels/client/trips/{id}/travelers/{position}/passport",
  "POST /api/catalog/hotels/intelligence/events",
  "GET /api/catalog/hotels/team",
  "GET /api/catalog/hotels/{id}",
  "GET /api/catalog/ziyarats",
  "POST /api/offers/saved",
  "GET /api/offers/saved/{id}",
  "PATCH /api/offers/saved/{id}",
  "POST /api/offers/saved/{id}/booking",
  "GET /api/offers/saved/{id}/thread",
  "POST /api/offers/saved/{id}/thread",
  "POST /api/package/booking-contact/email/confirm",
  "POST /api/package/booking-contact/email/start",
  "POST /api/package/booking-contact/recover",
  "POST /api/package/booking-contact/sms/confirm",
  "POST /api/package/booking-contact/sms/start",
  "PATCH /api/package/booking/{id}",
  "PATCH /api/package/booking/{id}/contact",
  "PATCH /api/package/booking/{id}/customization",
  "GET /api/package/booking/{id}/itinerary",
  "DELETE /api/package/booking/{id}/share",
  "POST /api/package/booking/{id}/share",
  "POST /api/package/booking/{id}/verified-email",
  "POST /api/package/booking/{id}/verified-phone",
  "POST /api/package/care-requests",
  "POST /api/package/client/account/activate",
  "POST /api/package/client/account/activate/email/confirm",
  "POST /api/package/client/account/activate/email/start",
  "POST /api/package/client/account/activate/sms/confirm",
  "POST /api/package/client/account/activate/sms/start",
  "POST /api/package/client/account/apple/link",
  "POST /api/package/client/account/apple/sign-in",
  "POST /api/package/client/account/apple/unlink",
  "POST /api/package/client/account/booking-session",
  "POST /api/package/client/account/email/confirm",
  "POST /api/package/client/account/email/start",
  "POST /api/package/client/account/google/link",
  "POST /api/package/client/account/google/sign-in",
  "POST /api/package/client/account/google/unlink",
  "POST /api/package/client/account/login",
  "POST /api/package/client/account/login/email/confirm",
  "POST /api/package/client/account/login/email/start",
  "POST /api/package/client/account/login/sms/confirm",
  "POST /api/package/client/account/login/sms/start",
  "POST /api/package/client/account/password/recovery/confirm",
  "POST /api/package/client/account/password/recovery/start",
  "POST /api/package/client/account/phone/confirm",
  "POST /api/package/client/account/phone/start",
  "GET /api/package/client/account/phone/status",
  "GET /api/package/client/account/public-card",
  "POST /api/package/client/account/register/email/confirm",
  "POST /api/package/client/account/register/email/start",
  "POST /api/package/client/account/register/sms/confirm",
  "POST /api/package/client/account/register/sms/start",
  "GET /api/package/client/account/security",
  "POST /api/package/client/account/security/authorize/apple",
  "POST /api/package/client/account/security/authorize/google",
  "POST /api/package/client/account/security/authorize/password",
  "POST /api/package/client/account/security/claim-primary",
  "POST /api/package/client/account/security/password/change",
  "POST /api/package/client/account/security/phone/confirm",
  "POST /api/package/client/account/security/phone/start",
  "POST /api/package/client/account/security/recovery/confirm",
  "POST /api/package/client/account/security/recovery/start",
  "POST /api/package/client/account/security/register",
  "DELETE /api/package/client/account/security/sessions/{id}",
  "GET /api/package/client/account/wallet-pass",
  "POST /api/package/estimate",
  "GET /api/package/flights/data",
  "GET /api/package/flights/detail",
  "GET /api/package/flights/recommendations",
  "POST /api/package/flights/recommendations/resolve",
  "POST /api/package/flights/search",
  "GET /api/package/health",
  "GET /api/package/hotel/{id}/pricing-sources",
  "GET /api/package/hotel/{id}/room-categories",
  "GET /api/package/nuitee/hotel",
  "GET /api/package/nuitee/hotels",
  "POST /api/package/nuitee/rates",
  "GET /api/package/nuitee/reviews",
  "GET /api/package/primary-hotel",
  "POST /api/package/quote",
  "POST /api/package/quote/commit/{id}",
  "POST /api/package/smart/plan",
  "GET /api/package/storefront/flights",
  "GET /api/services/advisor/audio",
  "GET /api/services/advisor/translations",
  "GET /api/storefront/packages",
  "POST /api/storefront/packages",
  "POST /api/storefront/packages/snapshot",
  "GET /api/storefront/packages/{id}",
  "GET /api/telegram/link",
  "POST /api/telegram/link",
  "GET /api/services/weather",
  "GET /api/services/fx",
  "GET /api/services/prayer",
  "GET /api/services/advisor/audio/{id}/{id}",
  "GET /api/catalog/hotels/client/trips/{id}/media/{id}",
  "GET /api/catalog/hotels/client/trips/{id}/payme-qr"
];
const exact = new Set(patterns.filter(p=>!p.includes('{')));
const dynamic = patterns.filter(p=>p.includes('{')).map(p=>p.split('/'));
function matches(method, path) {
  if (path.includes('//') || /%2f|%5c|%00/i.test(path)) return false;
  const name = method+' '+path;
  if (exact.has(name)) return true;
  const input = name.split('/');
  return dynamic.some(row=>input.length===row.length && row.every((v,i)=>
    v==='{id}' ? input[i].length>0 : v==='{position}' ? /^[0-9]+$/.test(input[i]) : v===input[i]));
}
function mobile(req,u) {
  if (u.hostname!==host || req.headers.has('origin') || req.headers.has('sec-fetch-site')) return false;
  const marker=req.headers.get('X-Iumrah-Client');
  if (marker!==label && (marker || !/^iumrah-ios-beta\/(0\.2[567])$/i.test(req.headers.get('user-agent')||''))) return false;
  if (req.method==='POST' && u.pathname==='/api/bookings' && !/^application\/json\b/i.test(req.headers.get('content-type')||'')) return false;
  return matches(req.method,u.pathname);
}
const allow = ('HOTELS_DB BOOKINGS_DB FLIGHTS_DB PASSPORTS HOTELS_MEDIA TELEGRAM_ASSETS '+
 'PACKAGE_QUOTE_SEAL_KEY IUMRAH_SESSION_SECRET IUMRAH_TELEGRAM_BOT_TOKEN TELEGRAM_LOGIN_CLIENT_ID '+
 'ACCOUNT_EMAIL_FROM ACCOUNT_EMAIL_REPLY_TO RESEND_API_KEY DEVSMS_API_TOKEN '+
 'APPLE_BUNDLE_ID APPLE_WEB_CLIENT_ID APPLE_TEAM_ID GOOGLE_SERVER_CLIENT_ID APNS_PRIVATE_KEY APNS_KEY_ID FCM_SERVICE_ACCOUNT_JSON '+
 'WALLET_CERT_PEM WALLET_WWDR_CERT_PEM WALLET_KEY_PEM WALLET_PASS_TYPE_ID WALLET_ORGANIZATION_NAME WALLET_TEAM_ID IUMRAH_PUBLIC_ID_ORIGIN '+
 'NUITEE_API_KEY IGNAV_API_KEY IGNAV_MONTHLY_REQUEST_BUDGET TRAVELPAYOUTS_API_TOKEN AERODATABOX_RAPIDAPI_KEY AERODATABOX_RAPIDAPI_KEY_BACKUP '+
 'ADVISOR_SUPABASE_URL ADVISOR_SUPABASE_ANON_KEY').split(' ');
function native(env,ctx) {
  const e=Object.fromEntries(allow.filter(k=>env[k]!=null).map(k=>[k,env[k]]));
  if (!e.HOTELS_DB || !e.BOOKINGS_DB || !e.FLIGHTS_DB || !e.IUMRAH_SESSION_SECRET || !e.PACKAGE_QUOTE_SEAL_KEY) throw Error('client configuration');
  Object.assign(e,{KEPLER_CLIENT_MODE:'rust-v1',KEPLER_CLIENT_HOST:host,KEPLER_PUBLIC_SERVICES_MODE:'live-v1',
    KEPLER_IDENTITY_PROVIDER_MODE:'live-v1',KEPLER_IOS_DELIVERY:'live-v1', KEPLER_CLIENT_SCHEDULER:'ios-only-v1'});
  return new client(ctx,e);
}
const json=(data,status=200)=>Response.json(data,{status,headers:{'cache-control':'no-store','x-iumrah-api':label}});
async function probe(env,ctx,origin) {
  const h=native(env,ctx);
  const get=path=>h.fetch(new Request(origin+path,{headers:{'X-Iumrah-Client':label}}));
  const health=await (await get(readiness)).json();
  if(health.ok!==true||health.scope!=='rust-client'||!health.schema)return json({ok:false,schema:false},503);
  const pack=await (await get('/api/package/health')).json();
  const search=await get('/api/airports?q=TAS');
  const denied=await get('/api/catalog/hotels/client/trips');
  const ok=pack.ok===true&&pack.quoteSealingMode==='dedicated'&&pack.bookingRoomColumnsReady===true&&
      search.status===200&&(await search.text()).includes('TAS')&&[401,403].includes(denied.status);
  return json({ok,scope:'rust-client',release:label,schema:true,routes:patterns.length},ok?200:503);
}
// The mobile endpoint must never fall through to the shared legacy router.
// Only the public handoff and the two client AASA paths belong on the web.
const familySites = new Set(['iumrah.app','go.iumrah.app','iumrah.uz','go.iumrah.uz','iumrah.us',host]);
const familyPaths = ['/family/invite/*','/family/invite'];
const clientIDs = new Set(['HVT4U96286.com.iumrah.app','2DQ678JTNG.com.iumrah.app']);
async function associatedDomains(req,env,ctx) {
  const original = await common.fetch(req,env,ctx);
  if (!original.ok && original.status!==404) return original;
  const data = original.ok ? await original.clone().json().catch(()=>null) : {applinks:{details:[]}};
  if(!Array.isArray(data?.applinks?.details)) return original;
  // A dedicated entry prevents unrelated applications in a shared record
  // from being associated with a family link. Keep all existing services.
  const details=data.applinks.details;
  const covered = details.some(d=>Array.isArray(d.appIDs) && [...clientIDs].every(id=>d.appIDs.includes(id))
       && familyPaths.every(path=>d.components?.some(c=>c['/']===path && !c.exclude)));
  if(covered)return original;
  details.unshift({appIDs:[...clientIDs],components:familyPaths.map(path=>({'/':path}))});
  return Response.json(data,{headers:{'cache-control':'public, max-age=900','x-content-type-options':'nosniff'}});
}
export default {
  async fetch(req,env,ctx) {
    const u=new URL(req.url);
    if(u.pathname===readiness && req.method==='GET'){
      if(u.hostname!==host && !/^[a-f0-9]{8}-iumrah-backend\.helloiumrah\.workers\.dev$/.test(u.hostname))return json({ok:false},404);
      try {return await probe(env,ctx,u.hostname===host?u.origin:'https://'+host)} catch {return json({ok:false},503)}
    }
    if (familySites.has(u.hostname) && req.method==='GET') {
      if(u.pathname==='/.well-known/apple-app-site-association')return associatedDomains(req,env,ctx);
      if (u.pathname==='/family/invite' || u.pathname.startsWith('/family/invite/')) {
        if(!/^\/family\/invite(?:\/[a-f0-9]{64})?$/.test(u.pathname))return json({ok:false},404);
        try {
          // Only the validated path is passed on. Cookies and credentials never accompany a browser handoff.
          const internal = new URL('https://'+host+u.pathname);
          if (u.pathname==='/family/invite') internal.search=u.search;
          return await native(env,ctx).fetch(new Request(internal));
        } catch {return json({ok:false,error:'FAMILY_UNAVAILABLE'},503)}
      }
    }
    if(!mobile(req,u)){
      if(u.pathname==='/api/package/family/invitations' || req.headers.has('X-Family-Session'))return json({ok:false},404);
      return common.fetch(req,env,ctx);
    }
    try {
      const result=await native(env,ctx).fetch(req);
      const headers=new Headers(result.headers);
      headers.set('x-iumrah-api',label);
      return new Response(result.body,{status:result.status,statusText:result.statusText,headers});
    } catch {return json({ok:false,error:'CUSTOMER_API_UNAVAILABLE'},503)}
  },
  async scheduled(event,env,ctx){
    // Only receipts created by this client and its R2 deletion queue.
    // The shared worker is the sole owner of every other periodic job.
    const jobs=Promise.resolve().then(()=>native(env,ctx).scheduled(event));
    ctx.waitUntil(jobs);
    return common.scheduled(event,env,ctx);
  }
};
