import assert from 'node:assert/strict'
import {test} from 'node:test'
import {catalogue,probe,readGrant,revoke,settings} from './hosted.mjs'
import {now,random,seal} from './auth.mjs'

const access='oauth-'+random()
const model='fixture-model'
const authority='https://auth.openai.com'
const metadata={issuer:authority,authorization_endpoint:authority+'/authorize',jwks_uri:authority+'/keys',
  token_endpoint:authority+'/token',revocation_endpoint:authority+'/revoke'}
const headers={'content-type':'text/event-stream'}
const raw=event=>'data: '+JSON.stringify(event)+'\n\n'

async function config() {
  const cfg=await settings({OWNER_ORIGIN:'https://owner.example.test',OWNER_EMAIL:'owner@example.test',
    ACCESS_AUD:'fixture',ACCESS_TEAM_DOMAIN:'example.cloudflareaccess.com',
    OWNER_SEAL_KEY:random(),SIWC_CLIENT_ID:'oaiapp_fixture',SIWC_CLIENT_AUTH:'none',
    SIWC_APPROVED_PROFILE:'hosted-plan-responses-v1',SIWC_PLAN_SCOPES:'fixture-only'})
  assert.ok(cfg)
  return cfg
}
async function record(cfg,expires,accessToken=access) {
  const {key,binding}=cfg
  const sealed=await seal(key,'grant:'+binding+':'+expires,{accessToken,expires})
  return {binding,expires,sealed}
}

test('neither an API key nor a malformed bearer or model can generate an outbound request',async t=>{
  const outbound=t.mock.method(globalThis,'fetch',()=>assert.fail('unexpected request'))
  const cfg=await config()
  for (const token of ['sk-proj-synthetic','sk-synthetic','a,b','a b','one\ntwo','',null,'x'.repeat(24577)]) {
    await assert.rejects(catalogue(token))
    await assert.rejects(probe(token,model))
    await assert.rejects(readGrant(await record(cfg,now()+300,token),cfg))
  }
  await assert.rejects(probe(access,'malformed/model'))
  assert.equal(outbound.mock.callCount(),0)
})

test('expired credentials can only be used for revocation, to the trusted advertised endpoint',async t=>{
  const cfg=await config()
  const expired=await record(cfg,now()-10)
  for (const row of [expired,await record(cfg,now()+20),await record(cfg,now()+86400)])
    await assert.rejects(readGrant(row,cfg))
  const valid=await record(cfg,now()+300)
  assert.equal(await readGrant(valid,cfg),access)
  await assert.rejects(readGrant({...valid,expires:valid.expires+10},cfg))
  let endpoint='https://other.example.test/revoke',requests=0,revoked=0
  t.mock.method(globalThis,'fetch',async (url,init)=>{
    requests++
    assert.equal(init.redirect,'error')
    if (url===authority+'/.well-known/openid-configuration')
      return Response.json({...metadata,revocation_endpoint:endpoint})
    assert.equal(url,metadata.revocation_endpoint)
    assert.equal(init.method,'POST')
    assert.equal(init.body.get('token'),access)
    assert.equal(init.body.get('token_type_hint'),'access_token')
    assert.equal(init.body.get('client_id'),cfg.id)
    assert.equal(init.body.has('client_secret'),false)
    revoked++
    return new Response()
  })
  assert.equal(await revoke(expired,cfg),false)
  assert.equal(requests,1)
  endpoint=metadata.revocation_endpoint
  assert.equal(await revoke(expired,cfg),true)
  assert.equal(revoked,1)
})

test('probe releases the caller while headers are stalled, then discards any late stream',async t=>{
  const controller=new AbortController()
  let cancelled=false
  const started=Promise.withResolvers()
  const pending=Promise.withResolvers()
  t.mock.method(AbortSignal,'timeout',ms=>{assert.equal(ms,30000);return controller.signal})
  t.mock.method(globalThis,'fetch',async (_url,init)=>{
    assert.equal(init.signal,controller.signal)
    started.resolve()
    return pending.promise
  })
  const job=probe(access,model)
  await started.promise
  controller.abort()
  await assert.rejects(job,{name:'AbortError'})
  pending.resolve(new Response(new ReadableStream({cancel(){cancelled=true}}),{headers}))
  await new Promise(resolve=>setImmediate(resolve))
  assert.equal(cancelled,true)
})

test('a timed-out verification cannot leave an active stream or accept provisional OK',async t=>{
  const controller=new AbortController()
  const reading=Promise.withResolvers()
  let cancelled=false
  t.mock.method(AbortSignal,'timeout',()=>controller.signal)
  t.mock.method(globalThis,'fetch',async ()=>new Response(new ReadableStream({
    start(c){c.enqueue(Buffer.from(raw({type:'response.output_text.delta',delta:'OK'})))},
    pull(){reading.resolve()},cancel(){cancelled=true}
  }),{headers}))
  const job=probe(access,model)
  await reading.promise
  controller.abort()
  await assert.rejects(job,{name:'AbortError'})
  assert.equal(cancelled,true)
})

test('structured errors for a streamed probe preserve recovery semantics and discard upstream details',async t=>{
  let frame
  t.mock.method(globalThis,'fetch',async ()=>new Response(raw(frame),{headers:{...headers,'retry-after':'120'}}))
  for(const [code,status] of [
    ['subscription_sharing_invalid_user',401],['subscription_sharing_user_not_eligible',403],
    ['chatpass_v2_invalid_authorization_context',403],['subscription_sharing_route_not_supported',403],
    ['subscription_sharing_usage_limit_exceeded',429],['subscription_sharing_usage_unavailable',503],
    ['subscription_sharing_user_unavailable',503],['subscription_sharing_unsupported_capability',400]
  ]) {
    const error={code,message:'private upstream detail'}
    for (frame of [{type:'error',...error},{type:'response.failed',response:{status:'failed',error}}])
      await assert.rejects(probe(access,model),{message:'upstream',cause:status,retryAfter:'120'})
  }
})
