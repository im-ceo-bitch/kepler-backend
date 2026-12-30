// Offline tests of the exact release template, with fake services in memory.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
const template = readFileSync(new URL('../docs/release-master12/deploy-iumrah-backend.yml',import.meta.url),'utf8');
const code=template.split("<<'ROUTER_EOF'\n")[1].split('          ROUTER_EOF\n')[0]
  .replace(/^          /gm,'').replace(/^import .*;|^export \{.*;$/gm,'').replace('export default {','return {');
const secret='UNSAFE-canary';
const env={BUSINESS_DB:{},HOTELS_DB:'legacy',KEPLER_ACTIVE_SALE_DOC_KEY:secret,
  KEPLER_BUSINESS_PAY_CONFIG:'never',KEPLER_SUPPLIER_PAY_CONFIG:'never',KEPLER_GATEWAY:'never'};
const req=path=>new Request('https://iumrah-backend.helloiumrah.workers.dev'+path);
function adapter(handlers={}) {
  const logs=[];
  const router=new Function('legacy','rust','console',code)(handlers.legacy,handlers.rust,{warn:v=>logs.push(JSON.parse(v))});
  return {logs,router};
}
test('explicit release only, separate Business bindings, no payment capability',async()=>{
  assert.match(template,/if: github.ref .*workflow_dispatch.*!inputs.source_sha.*vars.IUMRAH_BUSINESS_APPROVED_SHA == github.sha/);
  let seen,legacy;
  const {router,logs}=adapter({rust:{fetch(_,scope){seen=scope;return Response.json({ok:true})}},
    legacy:{fetch(_,scope){legacy=scope;return Response.json({})}}});
  await router.fetch(req('/api/business/v1/organizations'),env,{});
  assert.equal(seen.HOTELS_DB,env.BUSINESS_DB);
  assert.equal(seen.KEPLER_ACTIVE_SALE_DOC_KEY,secret);
  assert(!Object.keys(seen).some(x=>x.includes('PAY_CONFIG') || x==='KEPLER_GATEWAY'));
  await router.fetch(req('/api/package/client/account/login'),env,{});
  assert.deepEqual(legacy,{HOTELS_DB:'legacy'});
  assert.equal(logs.length,0);
});
test('safe correlation on thrown error, missing binding and return code',async()=>{
  for (const fail of ['throw','missing','503']) {
    const {router,logs}=adapter({rust:{fetch(){if(fail==='throw')throw Error(secret); return Response.json({ok:false},{status:503})}}});
    const res=await router.fetch(req('/api/business/v1/organizations/'+secret+'?ticket='+secret),fail==='missing'?{}:env,{});
    assert.equal(res.status,503);
    assert.equal(res.headers.get('cache-control'),'no-store');
    assert.equal(logs.length,1);
    assert.equal(logs[0].event,'business_failure');
    assert.match(logs[0].id,/^[a-f0-9-]{36}$/);
    assert.equal(logs[0].id,res.headers.get('x-iumrah-incident'));
    assert(!JSON.stringify(logs).includes(secret));
    assert(!(await res.text()).includes(secret));
  }
});
test('AASA extends only matching iOS client and leaves unrelated routes intact',async()=>{
  const original={applinks:{details:[{appID:'A123456789.com.iumrah.app',paths:['/existing']},{appID:'OTHER',paths:['/x']}]}};
  const {router}=adapter({legacy:{fetch(){return Response.json(original)}}});
  const res=await router.fetch(new Request('https://iumrah.app/.well-known/apple-app-site-association'),env,{});
  const entries=(await res.json()).applinks.details;
  assert.deepEqual(entries[0].paths,['/existing','/connect']);
  assert.deepEqual(entries[1],original.applinks.details[1]);
});
