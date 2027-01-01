import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {test} from 'node:test';

const src = await readFile(new URL('../deploy/kepler-client-release.mjs', import.meta.url),'utf8');
const mock = `
const common={fetch:async req=>Response.json({webcredentials:{apps:['unrelated']},
  applinks:{details:[{appIDs:['unrelated'],components:[{'/':'/prior/*'}]}]} })};
class client {
 async fetch(req){return Response.json({native:true,path:new URL(req.url).pathname,
    hasSession:req.headers.has('X-Family-Session'),hasCookie:req.headers.has('Cookie')});}
}
`;
const {default: router} = await import('data:text/javascript;base64,'+
    Buffer.from(mock+src.slice(src.indexOf('const host ='))).toString('base64'));
const env={HOTELS_DB:{},BOOKINGS_DB:{},FLIGHTS_DB:{},IUMRAH_SESSION_SECRET:'local',PACKAGE_QUOTE_SEAL_KEY:'local'};
const api='https://iumrah-backend.helloiumrah.workers.dev/api/package/family/invitations';
const site='https://iumrah.app';
const call=(url,method='GET',headers={})=>router.fetch(new Request(url,{method,headers}),env,{});
test('The mobile endpoint is isolated and preserves the install credential', async()=>{
 const r=await call(api,'POST',{'X-Iumrah-Client':'ios-rust-2.1','X-Family-Session':'test'});
 assert.equal(r.status,200);
 assert.equal(r.headers.get('x-iumrah-api'),'ios-rust-2.1');
 assert.deepEqual(await r.json(),{native:true,path:'/api/package/family/invitations',hasSession:true,hasCookie:false});
 assert.equal((await call(api,'POST',{'Origin':site})).status,404);
 assert.equal((await call(api,'GET')).status,404);
});
test('Apple associations preserve previous apps, scopes and web credentials',async()=>{
 const r=await call(site+'/.well-known/apple-app-site-association');
 const data=await r.json();
 assert.deepEqual(data.webcredentials.apps,['unrelated']);
 assert.deepEqual(data.applinks.details[1],{appIDs:['unrelated'],components:[{'/':'/prior/*'}]});
 assert.deepEqual(data.applinks.details[0].components.map(x=>x['/']),['/family/invite/*','/family/invite']);
 assert.deepEqual(data.applinks.details[0].appIDs,['HVT4U96286.com.iumrah.app','2DQ678JTNG.com.iumrah.app']);
});
test('Browser handoff does not forward browser cookies, identity or session',async()=>{
 const path='/family/invite/'+'e'.repeat(64);
 const r=await call(site+path,'GET',{Cookie:'test=local','X-Family-Session':'test'});
 assert.deepEqual(await r.json(),{native:true,path,hasSession:false,hasCookie:false});
 assert.equal((await call(site+path+'bad')).status,404);
});
