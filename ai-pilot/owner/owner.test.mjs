import {test} from 'node:test'
import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'
import {DatabaseSync} from 'node:sqlite'
import {Script} from 'node:vm'
import {handleOwner,isOwner,getActiveProvider,isRevisionActive} from './index.mjs'
import {base64url, digest, now, random} from './auth.mjs'

const schema = readFileSync(new URL('schema.sql',import.meta.url),'utf8')
const origin = 'https://admin.example.test'
const auth = 'https://auth.openai.com'
const issuer = 'https://example.cloudflareaccess.com'
const model = 'visible-model'
const secret = random()
const token = 'fixture-'+random()
const keys = await crypto.subtle.generateKey({
  name:'RSASSA-PKCS1-v1_5',hash:'SHA-256',modulusLength:2048,publicExponent:Uint8Array.of(1,0,1)
},true,['sign','verify'])
const jwk = {...await crypto.subtle.exportKey('jwk',keys.publicKey),kid:'main'}
const encode = value=>base64url(Buffer.from(JSON.stringify(value)))
async function jwt(claims) {
  const payload=encode({alg:'RS256',kid:'main'})+'.'+encode({exp:now()+600,iat:now(),sub:'pilot-user',...claims})
  const sig = await crypto.subtle.sign('RSASSA-PKCS1-v1_5',keys.privateKey,Buffer.from(payload))
  return payload+'.'+base64url(sig)
}
const cf = {type:'app',email:'owner@example.test',iss:issuer,aud:['pilot']}
const assertion = await jwt(cf)

async function setup(t) {
  const db = new DatabaseSync(':memory:')
  db.exec(readFileSync(new URL('../schema.sql',import.meta.url),'utf8'))
  db.exec(schema)
  const env = {OWNER_ORIGIN:origin,OWNER_EMAIL:cf.email,ACCESS_AUD:'pilot',ACCESS_TEAM_DOMAIN:new URL(issuer).hostname,
    OWNER_SEAL_KEY:random(),SIWC_CLIENT_ID:'oaiapp_fixture',SIWC_CLIENT_AUTH:'client_secret_post',
    SIWC_CLIENT_SECRET:secret,SIWC_APPROVED_PROFILE:'hosted-plan-responses-v1',SIWC_PLAN_SCOPES:'fixture-only',
    AI_DB:{prepare(sql) {
      const stmt=db.prepare(sql)
      const bind=(...args)=>({first:()=>stmt.get(...args)??null,run:()=>stmt.run(...args)})
      return {...bind(),bind}
    }}
  }
  const row=()=>db.prepare('SELECT * FROM owner_config').get()
  const state = {calls:[],denied:false,scope:'openid email profile fixture-only',nonce:null,terminal:'completed',output:'OK',metadata:{},info:{}}
  const original=globalThis.fetch
  t.after(()=>{globalThis.fetch=original; db.close()})
  globalThis.fetch=async (url,init)=>{
    state.calls.push(url)
    assert.equal(init.redirect,'error')
    if (url===auth+'/jwks') state.beforeKeys?.()
    if (url===issuer+'/cdn-cgi/access/certs'||url===auth+'/jwks') return Response.json({keys:[jwk]})
    if (url===auth+'/.well-known/openid-configuration') return Response.json({issuer:auth,
      authorization_endpoint:auth+'/authorize',token_endpoint:auth+'/token',jwks_uri:auth+'/jwks',
      revocation_endpoint:auth+'/revoke',...state.metadata})
    if (url===auth+'/token'||url===auth+'/revoke') {
      const credentials=new Headers(init.headers).get('Authorization')
      if (env.SIWC_CLIENT_AUTH==='client_secret_basic') {
        const expected=env.SIWC_CLIENT_ID+':'+encodeURIComponent(env.SIWC_CLIENT_SECRET).replaceAll('%20','+')
        assert.ok(credentials==='Basic '+btoa(expected))
        assert.equal(init.body.has('client_secret'),false)
        assert.equal(init.body.has('client_id'),false)
      } else {
        assert.equal(credentials,null)
        assert.equal(init.body.get('client_id'),env.SIWC_CLIENT_ID)
        assert.equal(init.body.get('client_secret'),env.SIWC_CLIENT_AUTH==='none'?null:secret)
      }
    }
    if (url===auth+'/token') {
      assert.equal(init.body.get('redirect_uri'),origin+'/owner/callback')
      assert.equal(await digest(init.body.get('code_verifier')),state.challenge)
      return Response.json({id_token:await jwt({iss:auth,nonce:state.nonce,aud:env.SIWC_CLIENT_ID,email:cf.email,email_verified:true,...state.info}),
        access_token:token,expires_in:1800,scope:state.scope,token_type:'Bearer',...state.tokens})
    }
    if (url===auth+'/revoke') {
      assert.equal(init.body.get('token'),token)
      return new Response(null,{status:200})
    }
    assert.equal(init.headers.Authorization,'Bearer '+token)
    if (state.denied) return new Response(null,{status:401})
    if (url==='https://api.openai.com/v1/models') await state.beforeCatalogue?.()
    if (url==='https://api.openai.com/v1/models') return Response.json({models:[
      {visibility:'hide',slug:'hidden'}, {visibility:'list',slug:state.listed??model,display_name:'Test'},
      {visibility:'list',slug:state.listed??model}, {visibility:'list',slug:'<invalid>'}
    ]})
    if (url==='https://api.openai.com/v1/responses') {
      const body=JSON.parse(init.body)
      assert.equal(body.model,model)
      assert.equal(body.store,false)
      assert.equal(body.stream,true)
      assert.ok(!('max_output_tokens' in body))
      assert.equal(body.tools[0].type,'namespace')
      assert.equal(body.tools[0].name,'iumrah')
      assert.equal(body.tools[0].tools.length,3)
      assert.equal(body.tools[0].tools[2].name,'suggest_action')
      assert.equal(body.tools[0].tools[2].strict,true)
      assert.equal(body.tools[0].tools[1].name,'plan_trip')
      assert.equal(body.tools[0].tools[1].strict,true)
      assert.equal(body.tools[0].tools[0].name,'search_hotels')
      assert.equal(body.tools[0].tools[0].strict,true)
      assert.equal(body.parallel_tool_calls,false)
      assert.match(body.instructions,/search_hotels/)
      assert.match(body.instructions,/plan_trip/)
      assert.deepEqual(body.input,[{role:'user',content:'Reply with only OK.'}])
      const blocks=[{type:'response.output_text.delta',delta:state.output}]
      if (state.terminal) blocks.push({type:'response.'+state.terminal,response:{
        status:state.terminal,model:state.model??model,error:state.error,output:state.items??[{type:'message',
          role:'assistant',status:'completed',phase:'final_answer',content:[{type:'output_text',text:state.output}]}]}})
      const raw=blocks.map(b=>'data: '+JSON.stringify(b)+'\r\n\r\n').join('')
      if (state.beforeResponse) await state.beforeResponse()
      return new Response(new ReadableStream({start(controller){
        for (let i=0;i<raw.length;i+=5) controller.enqueue(Buffer.from(raw.slice(i,i+5)))
        controller.close()
      }}),{headers:{'Content-Type':'text/event-stream; charset=utf-8'}})
    }
    assert.fail('unexpected fetch')
  }
  const call=(path,init={})=>handleOwner(new Request(origin+path,{...init,headers:{
    'Cf-Access-Jwt-Assertion':assertion,...init.headers
  }}),env,{})
  const post=(action,values={},headers={})=>call('/owner/'+action,{method:'POST',
    headers:{Origin:origin,'Content-Type':'application/json',...headers},body:JSON.stringify({revision:row().revision,...values})})
  async function start() {
    const r=await post('connect')
    assert.equal(r.status,200)
    const {url}=await r.json()
    assert.ok(!url.includes(secret))
    const p=new URL(url).searchParams
    assert.equal(p.get('code_challenge_method'),'S256')
    assert.equal(p.get('scope'),'openid profile email fixture-only')
    state.nonce=p.get('nonce')
    state.challenge=p.get('code_challenge')
    const cookie=r.headers.get('Set-Cookie')
    assert.match(cookie,/Secure; HttpOnly; SameSite=Lax/)
    state.cookie=cookie.split(';')[0]
    return (extra='&code=fixture-code',browser=cookie.split(';')[0])=>
      call('/owner/callback?state='+p.get('state')+extra,{headers:{Cookie:browser}})
  }
  async function connect() {
    const done=await start()
    const response=await done()
    assert.equal(response.status,303)
    assert.equal(response.headers.get('Location'),'/?signin=ok')
  }
  async function active() {
    await connect()
    assert.equal((await post('verify',{model})).status,200)
    assert.equal((await post('resume')).status,200)
  }
  return {env,row,state,call,post,start,connect,active,db}
}

test('owner access checks origin, signature, issuer, type, audience, expiry and allowlist',async t=>{
  const {env,call}=await setup(t)
  assert.equal(await isOwner(new Request(origin,{headers:{'Cf-Access-Authenticated-User-Email':cf.email}}),env),false)
  assert.equal(await isOwner(new Request('https://other.test/',{headers:{'Cf-Access-Jwt-Assertion':assertion}}),env),false)
  for (const bad of [{iss:auth},{aud:'not-pilot'},{type:'org'},{email:'other@example.test'},{exp:now()-1},{nbf:now()+100}]) {
    assert.equal((await call('/',{headers:{'Cf-Access-Jwt-Assertion':await jwt({...cf,...bad})}})).status,403)
  }
  const parts=assertion.split('.')
  parts[1]=encode({...cf,sub:'forged',iat:now(),exp:now()+100})
  assert.equal((await call('/',{headers:{'Cf-Access-Jwt-Assertion':parts.join('.')}})).status,403)
  const response=await call('/')
  assert.equal(response.status,200)
  assert.match(response.headers.get('Content-Security-Policy'),/frame-ancestors 'none'/)
  assert.match(response.headers.get('Cache-Control'),/no-store/)
  const html=await response.text()
  assert(!html.includes(secret) && !html.includes(assertion))
  new Script(html.match(/<script nonce="[^"]+">([\s\S]+)<\/script>/)[1])
})

test('CSRF checks and explicit hosted opt-in fail closed before OAuth',async t=>{
  const {env,post,state,call}=await setup(t)
  for (const headers of [{Origin:'https://elsewhere.test'},{Origin:''},{'Content-Type':'text/plain'},{'Sec-Fetch-Site':'cross-site'}]) {
    assert.equal((await post('connect',{},headers)).status,400)
  }
  assert.equal((await post('connect',{padding:'x'.repeat(2100)})).status,400)
  for (const key of ['SIWC_APPROVED_PROFILE','OWNER_SEAL_KEY','SIWC_CLIENT_SECRET','SIWC_CLIENT_ID','SIWC_PLAN_SCOPES']) {
    const old=env[key]
    delete env[key]
    assert.equal((await post('connect')).status,503)
    assert.equal((await (await call('/owner/status')).json()).configured,false)
    assert.equal(await getActiveProvider(env),null)
    env[key]=old
  }
  env.SIWC_PLAN_SCOPES='openid email'
  assert.equal((await post('connect')).status,503)
  assert(state.calls.every(c=>c===issuer+'/cdn-cgi/access/certs'))
})

test('OIDC state bound to browser, single-use on denial and success, exact redirect',async t=>{
  const {row,start,state}=await setup(t)
  const denied=await start()
  assert.equal((await denied('&error=access_denied')).headers.get('Location'),'/?signin=failed')
  assert.equal((await denied()).headers.get('Location'),'/?signin=failed')
  const done=await start()
  assert.equal((await done('&code=x','__Host-iumrah-owner=wrong')).headers.get('Location'),'/?signin=failed')
  assert.equal((await done()).headers.get('Location'),'/?signin=ok')
  assert.equal((await done()).headers.get('Location'),'/?signin=failed')
  assert.equal(state.calls.filter(url=>url===auth+'/token').length,1)
  assert.equal(row().enabled,0)
  assert(!JSON.stringify(row()).includes(token))
})

test('reject untrusted discovery, incorrect nonce, audience and absent plan grants',async t=>{
  const {row,start,state,post}=await setup(t)
  state.metadata.token_endpoint='https://other.test/token'
  assert.equal((await post('connect')).status,503)
  state.metadata={}
  for (const info of [{nonce:'wrong'},{aud:'other'},{aud:['oaiapp_fixture','other']},{iss:issuer},{azp:'other'},
    {email:'other@example.test'},{email:undefined},{email_verified:false},{email_verified:'true'},{email_verified:undefined}]) {
    state.info=info
    assert.equal((await (await start())()).headers.get('Location'),'/?signin=failed')
  }
  state.info={}
  state.scope='openid email'
  assert.equal((await (await start())()).headers.get('Location'),'/?signin=failed')
  assert.equal(row().sealed,null)
})

test('catalogue, real probe contract, explicit activation, CAS pause and revocation',async t=>{
  const {env,row,state,connect,call,post,db}=await setup(t)
  await connect()
  const status=await (await call('/owner/status')).json()
  assert(!JSON.stringify(status).includes(token))
  assert.deepEqual(status.models,[{id:model,label:'Test'}])
  assert.equal((await post('resume')).status,409)
  assert.equal((await post('verify',{model:'hidden'})).status,422)
  assert.equal((await post('verify',{model})).status,200)
  assert.equal(await getActiveProvider(env),null)
  assert.equal((await post('resume')).status,200)
  const revision=row().revision
  assert.deepEqual(await getActiveProvider(env),{accessToken:token,model,revision})
  assert.equal(await isRevisionActive(env,revision),true)
  assert.equal(await getActiveProvider({...env,OWNER_SEAL_KEY:random()}),null)
  assert.equal(await isRevisionActive({...env,SIWC_CLIENT_ID:'changed'},revision),false)
  db.exec(readFileSync(new URL('../schema.sql',import.meta.url),'utf8'))
  db.exec(schema)
  assert.equal(row().revision,revision)
  assert.equal((await post('pause',{revision:revision-1})).status,409)
  assert.equal((await post('pause')).status,200)
  assert.equal(await isRevisionActive(env,revision),false)
  assert.equal(await getActiveProvider(env),null)
  assert.equal((await post('resume')).status,200)
  const result=await (await post('disconnect')).json()
  assert.equal(result.revoked,true)
  assert(state.calls.includes(auth+'/revoke'))
  assert.equal(row().sealed,null)
  assert.equal(await getActiveProvider(env),null)
})

test('truncated, incomplete, empty, mismatched or malformed provider output cannot enable a model',async t=>{
  const {connect,state,row,post}=await setup(t)
  await connect()
  for (const probe of [{terminal:null},{terminal:'incomplete'},{output:''},{output:'No'},{model:'unselected'},
    {error:{code:'provider_error'}},{items:[{type:'function_call'}]}]) {
    Object.assign(state,{terminal:'completed',output:'OK',model,error:null,items:null},probe)
    assert.equal((await post('verify',{model})).status,502)
    assert.equal(row().verified,null)
    assert.equal((await post('resume')).status,409)
  }
})

test('late test cannot undo an in-flight disconnect',async t=>{
  const {connect,state,row,post}=await setup(t)
  await connect()
  state.beforeResponse=()=>post('disconnect')
  assert.equal((await post('verify',{model})).status,409)
  assert.equal(row().sealed,null)
  assert.equal(row().enabled,0)
})

test('expiry, corruption and provider denial fail closed',async t=>{
  const {active,state,db,env,row,call}=await setup(t)
  await active()
  const old=row()
  db.exec("UPDATE owner_config SET sealed='not-valid'")
  assert.equal(await getActiveProvider(env),null)
  db.prepare('UPDATE owner_config SET sealed=?,expires=?').run(old.sealed,now()-1)
  assert.equal(await isRevisionActive(env,old.revision),false)
  assert.equal(await getActiveProvider(env),null)
  db.prepare('UPDATE owner_config SET expires=?').run(old.expires)
  state.denied=true
  assert.equal((await call('/owner/status')).status,409)
  assert.equal(await getActiveProvider(env),null)
  assert.equal(row().sealed,null)
})

test('same-origin status detects withdrawal from the plan catalogue and closes the prior revision',async t=>{
  const {active,state,env,row,call}=await setup(t)
  await active()
  state.listed='replacement'
  const revision=row().revision
  assert.equal((await call('/owner/status',{headers:{'Sec-Fetch-Site':'cross-site'}})).status,403)
  assert.equal(row().revision,revision)
  const status=await (await call('/owner/status')).json()
  assert.equal(status.modelRemoved,true)
  assert.equal(status.enabled,false)
  assert.equal(status.model,null)
  assert.equal(await isRevisionActive(env,revision),false)
  assert.equal(await getActiveProvider(env),null)
})

test('verification shares the pilot allowance, survives disconnect and fails closed without migration',async t=>{
  const {call,post,env,db,state,connect}=await setup(t)
  env.PILOT_DAILY_MODEL_CALLS='1'
  await connect()
  const status=async()=> (await (await call('/owner/status')).json()).usage
  assert.equal((await status()).used,0)
  assert.equal((await post('verify',{model})).status,200)
  const usage=await status()
  assert.equal(usage.used,1)
  assert.equal(usage.limit,1)
  assert.equal(usage.retryAt,null)
  assert.equal(usage.resetAt%86400,0)
  assert.equal((await post('verify',{model})).status,429)
  assert.equal((await post('resume')).status,429)
  assert.equal((await post('disconnect')).status,200)
  assert.deepEqual(await status(),usage)
  await connect()
  db.exec('DROP TABLE ai_generation_budget')
  assert.equal(await status(),null)
  assert.equal((await post('verify',{model})).status,503)
  assert.equal(state.calls.filter(x=>x.endsWith('/responses')).length,1)
  assert.equal((await post('disconnect')).status,200)
})

test('09 owner sees explicit modes and only aggregate recent run counts, with no generation',async t=>{
  const {env,db,call}=await setup(t)
  const read=async()=> (await (await call('/owner/status')).json())
  const initial=await read()
  assert.deepEqual(initial.pilot,{bound:false,booking:false,deviceSpeech:false,recent:{total:0,completed:0,cancelled:0,pending:0,failed:0}})
  env.KEPLER={fetch(){throw Error('should not fetch')}}
  env.PILOT_BOOKING_MODE='sandbox-v1'
  env.PILOT_VOICE_MODE='device-text-v1'
  db.prepare("INSERT INTO ai_devices(id,expires,token_hash) VALUES('fixture-private-device',unixepoch()+600,'private-token')").run()
  const add=db.prepare("INSERT INTO ai_runs(id,device,started,mode,state) VALUES(?,'fixture-private-device',unixepoch()+?,'chat',?)")
  for(let i=0;i<52;i++) add.run('hidden-'+i,-12,'complete')
  for(const [i,code] of ['running','cancelled','provider_error','timeout'].entries())add.run('r'+i,0,code)
  add.run('other',-950,'timeout')
  add.run('future',600,'timeout')
  const s=await read()
  assert.deepEqual(s.pilot,{bound:true,booking:true,deviceSpeech:true,recent:{total:50,completed:46,cancelled:1,pending:1,failed:2}})
  assert.equal(s.usage.used,0)
  assert.doesNotMatch(JSON.stringify(s),/private-device|private-token|hidden-|provider_error|timeout/)
  env.PILOT_VOICE_MODE='other'
  db.exec('DROP TABLE ai_runs')
  const partial=await read()
  assert.equal(partial.pilot.recent,null)
  assert.equal(partial.pilot.deviceSpeech,false)
})

test('verification requires a matching terminal assistant message and cannot accept empty or conflicting output', async t=>{
  const {connect,state,row,post}=await setup(t)
  await connect()
  const message={type:'message',role:'assistant',status:'completed',phase:'final_answer',content:[{type:'output_text',text:'OK'}]}
  for(const items of [[],[{type:'message'}],[{...message,content:[{type:'output_text',text:'No'}]}],
    [{...message,status:'incomplete'}],[{...message,phase:'commentary'}],[{...message,role:'developer'}],
    [{...message,content:[{type:'refusal',refusal:'OK'}]}],[message,message]]) {
    state.items=items
    assert.equal((await post('verify',{model})).status,502)
    assert.equal(row().verified,null)
    assert.equal((await post('resume')).status,409)
  }
})

test('an inference denial requires a new verification but cannot pause a replacement session', async t=>{
  const {pauseDeniedRevision}=await import('./index.mjs')
  const {active,env,row,post}=await setup(t)
  await active()
  const old=row().revision
  await pauseDeniedRevision(env,old)
  assert.equal(row().verified,null)
  assert.equal(await getActiveProvider(env),null)
  assert.equal((await post('resume')).status,409)
  assert.equal((await post('verify',{model})).status,200)
  assert.equal((await post('resume')).status,200)
  const current=row().revision
  await pauseDeniedRevision(env,old)
  assert.equal(row().revision,current)
  assert.equal(await isRevisionActive(env,current),true)
})

test('offline activation → paired device → text speech → denied grant → leave, using the compiled gateway',async t=>{
  // SQLite is local. setup intercepts all owner fetches and fails on an
  // unexpected route. No credentials, cloud resources or audio are used.
  const {env,db,active,row,state,post}=await setup(t)
  const {makeService}=await import('../service.mjs')
  const owner=await import('./index.mjs')
  const gateway=await import('../gateway/pkg/kepler_ai_gateway.js')
  gateway.initSync({module:readFileSync(new URL('../gateway/pkg/kepler_ai_gateway_bg.wasm',import.meta.url))})
  env.PILOT_ORIGIN='https://pilot.example.test'
  env.PILOT_VOICE_MODE='device-text-v1'
  env.AI_DB.batch=statements=>statements.map(s=>s.run())
  const jobs=[]
  const route=makeService({owner,validate:gateway.validate_turn,Events:gateway.Events,inference:globalThis.fetch})
  const request=(site,path,body,headers)=>route(new Request(site+path,{method:'POST',headers:{
    'Content-Type':'application/json',...headers},body:JSON.stringify(body)}),env,{waitUntil:p=>jobs.push(p)})
  const pair=await request(origin,'/owner/pair',{}, {Origin:origin,'Cf-Access-Jwt-Assertion':assertion})
  const {code}=await pair.json()
  assert.ok(code)
  const grant=await (await request(env.PILOT_ORIGIN,'/v1/pair',{code})).json()
  assert.ok(grant.token && grant.token!==token)
  const send=(path,body={},headers={})=>request(env.PILOT_ORIGIN,'/v1/'+path,body,{
    Authorization:'Bearer '+grant.token,...headers})
  const capability=async()=> (await send('session')).json()
  assert.deepEqual(await capability(),{modelReady:false})
  await active()
  assert.deepEqual(await capability(),{modelReady:true})
  const {revision,transport,realtime}=await (await send('voice/session',{v:1})).json()
  assert.deepEqual({revision,transport,realtime},{revision:row().revision,transport:'device-text-v1',realtime:false})
  const speech=()=>send('voice/turn',{v:1,mode:'chat',locale:'en',runId:crypto.randomUUID(),
    messages:[{role:'user',text:'Reply with only OK.'}],travel:{v:1,render:1,controls:1}},
    {'X-Iumrah-Voice-Revision':String(revision)})
  const stream=await (await speech()).text()
  assert.deepEqual(stream.trim().split('\n').map(JSON.parse).map(e=>e.type),['start','delta','done'])
  for(const hidden of [model,token,grant.token,code,secret]) assert.ok(!stream.includes(hidden))
  state.denied=true
  assert.equal(JSON.parse((await (await speech()).text()).trim().split('\n').at(-1)).code,'provider_off')
  assert.equal((await post('resume')).status,409)
  assert.deepEqual(await capability(),{modelReady:false})
  assert.equal((await speech()).status,503)
  assert.equal(db.prepare('SELECT used FROM ai_generation_budget').get().used,3)
  await Promise.all(jobs)
  assert.equal((await send('leave')).status,200)
  assert.equal((await send('session')).status,401)
  assert.equal(db.prepare('SELECT count(*) AS n FROM ai_runs').get().n,0)
})

test('a slow catalogue read cannot report an obsolete active grant after a concurrent pause', async t=>{
  const {active,state,post,call,row}=await setup(t)
  await active()
  state.beforeCatalogue=async()=>{
    state.beforeCatalogue=null
    assert.equal((await post('pause')).status,200)
  }
  const response=await call('/owner/status')
  assert.equal(response.status,409)
  assert.deepEqual(await response.json(),{error:'stale'})
  const updated=await (await call('/owner/status')).json()
  assert.equal(updated.enabled,false)
  assert.equal(updated.revision,row().revision)
})

test('hosted OAuth rejects conflicting discovery, duplicate return fields and ambiguous browser sessions',async t=>{
  const {start,post,state,row}=await setup(t)
  for(const metadata of [
    {code_challenge_methods_supported:['plain']},
    {response_types_supported:['token']},
    {token_endpoint_auth_methods_supported:'client_secret_post'},
    {id_token_signing_alg_values_supported:['HS256']}
  ]) {
    state.metadata=metadata
    assert.equal((await post('connect')).status,503)
  }
  state.metadata={authorization_response_iss_parameter_supported:true}
  for(const suffix of ['&code=one','&code=one&iss='+auth+'&iss='+auth,'&code=one&iss='+auth+'&access_token=unexpected']) {
    assert.equal((await (await start())(suffix)).headers.get('Location'),'/?signin=failed')
  }
  const finish=await start()
  assert.equal((await finish('&code=one&iss='+auth,state.cookie+'; '+state.cookie)).headers.get('Location'),'/?signin=failed')
  assert.equal(state.calls.includes(auth+'/token'),false)
  assert.equal(row().sealed,null)
  await finish('&code=one&iss='+auth)
  assert.ok(row().sealed)
})

test('hosted plan cannot silently retain broader consent, API keys, invalid bearer credentials or unverified hashes',async t=>{
  const {start,state,row}=await setup(t)
  for(const [tokens,info] of [
    [{access_token:'sk-proj-synthetic'},{}],[{access_token:'value,second'},{}],
    [{scope:state.scope+' offline_access'},{}],[{scope:state.scope+' extra'},{}],
    [{refresh_token:'unexpected'},{}],[{},{at_hash:''}],[{},{c_hash:'wrong'}]
  ]) {
    state.tokens=tokens
    state.info=info
    assert.equal((await (await start())()).headers.get('Location'),'/?signin=failed')
    assert.equal(row().sealed,null)
  }
  const hash=async text=>base64url((await crypto.subtle.digest('SHA-256',Buffer.from(text))).slice(0,16))
  state.tokens={}
  state.info={at_hash:await hash(token),c_hash:await hash('fixture-code')}
  assert.equal((await (await start())()).headers.get('Location'),'/?signin=ok')
})

test('token lifetime starts before exchange and never extends while waiting for verification keys',async t=>{
  const {connect,state,row}=await setup(t)
  const clock=Date.now()
  let delay=0
  t.mock.method(Date,'now',()=>clock+delay)
  state.beforeKeys=()=>{delay=11000}
  state.tokens={expires_in:3600}
  await connect()
  assert.equal(row().expires,Math.floor(clock/1000)+3600)
})

test('the owner cannot finish after the flow or usable grant expired during verification',async t=>{
  const {start,state,row}=await setup(t)
  const clock=Date.now()
  let delay=0
  t.mock.method(Date,'now',()=>clock+delay)
  state.tokens={expires_in:61}
  state.beforeKeys=()=>{delay=32000}
  assert.equal((await (await start())()).headers.get('Location'),'/?signin=failed')
  assert.equal(row().sealed,null)
  delay=0
  state.tokens={expires_in:1800}
  state.info={exp:now()+1200}
  state.beforeKeys=()=>{delay=600000}
  assert.equal((await (await start())()).headers.get('Location'),'/?signin=failed')
  assert.equal(row().sealed,null)
})

test('quota failure inside verification SSE pauses future calls without consuming an automatic retry',async t=>{
  const {connect,state,row,post,db}=await setup(t)
  await connect()
  state.terminal='failed'
  state.error={code:'subscription_sharing_usage_limit_exceeded',message:'sensitive'}
  const result=await post('verify',{model})
  assert.deepEqual(await result.json(),{error:'limit'})
  assert.ok(row().sealed)
  assert.equal(row().verified,null)
  assert.ok(db.prepare('SELECT blocked_until FROM ai_generation_budget').get().blocked_until>now())
  assert.equal((await post('verify',{model})).status,429)
  assert.equal(state.calls.filter(s=>s.endsWith('/responses')).length,1)
})

test('a late subscription denial during the app stream pauses only the rejected revision',async t=>{
  const {active,env,row,state}=await setup(t)
  const {perform}=await import('../responses.mjs')
  const owner=await import('./index.mjs')
  await active()
  const provider=await getActiveProvider(env)
  const emit=()=>assert.fail('no provisional output or provider detail expected')
  const ctx={env,owner,provider,turn:{mode:'chat',locale:'en',messages:[{role:'user',text:'Reply with only OK.'}],
    travel:{v:1,render:1,controls:1}},signal:new AbortController().signal,check:async()=>{},emit,inference:globalThis.fetch}
  state.terminal='failed'
  state.error={code:'subscription_sharing_usage_unavailable'}
  await assert.rejects(perform(ctx),{code:'provider_error'})
  assert.equal(row().enabled,1)
  state.error={code:'subscription_sharing_usage_limit_exceeded'}
  await assert.rejects(perform(ctx),{code:'limit'})
  assert.ok((await (await import('../budget.mjs')).generationUsage(env)).retryAt>now())
  state.error={code:'chatpass_v2_scope_not_authorized'}
  await assert.rejects(perform(ctx),{code:'provider_off'})
  assert.equal(row().enabled,0)
  assert.equal(await getActiveProvider(env),null)
  const next=row().revision
  await assert.rejects(perform(ctx),{code:'provider_off'})
  assert.equal(row().revision,next)
})

test('a separate ChatGPT owner email is verified, pinned in the grant and grants no console access',async t=>{
  const {env,post,start,active,row,state,call}=await setup(t)
  for (const invalid of ['',null,false,'invalid','a@b@c','a@.test','a@bad..domain','a@host','x@y,abc@example.test',' abc@example.test','x\0@example.test']) {
    env.SIWC_OWNER_EMAIL=invalid
    assert.equal((await post('connect')).status,503)
  }
  env.SIWC_OWNER_EMAIL='PlanOwner@example.test'
  assert.equal((await (await start())()).headers.get('Location'),'/?signin=failed')
  state.info={email:'planowner@example.test',email_verified:false}
  assert.equal((await (await start())()).headers.get('Location'),'/?signin=failed')
  state.info.email_verified=true
  await active()
  const revision=row().revision
  assert.equal(await isRevisionActive(env,revision),true)
  assert.equal((await call('/',{headers:{'Cf-Access-Jwt-Assertion':await jwt({...cf,email:state.info.email})}})).status,403)
  assert.equal(await getActiveProvider({...env,SIWC_OWNER_EMAIL:'replacement@example.test'}),null)
  delete env.SIWC_OWNER_EMAIL
  assert.equal(await isRevisionActive(env,revision),false)
  assert.equal(await getActiveProvider(env),null)
})

// Exercise the direct login through the same HTTP dispatcher used for pairing
// and diagnostics. No Access assertion is supplied unless explicitly tested.
const adminCookie='__Host-iumrah-admin='
const flowCookie='__Host-iumrah-owner='
const cookieFor=(response,name)=>response.headers.getSetCookie().find(value=>value.startsWith(name))
function cleared(response,name) {
  const cookie=cookieFor(response,name)
  assert.ok(cookie?.startsWith(name+';'))
  assert.match(cookie,/Path=\/; Secure; HttpOnly; SameSite=Lax; Max-Age=0$/)
}
async function directOwner(t) {
  const {env,state,db,row}=await setup(t)
  env.OWNER_AUTH='chatgpt-v1'
  env.PILOT_ORIGIN='https://pilot.example.test'
  env.AI_DB.batch=statements=>statements.map(s=>s.run())
  const {makeService}=await import('../service.mjs')
  const service=makeService({owner:await import('./index.mjs')})
  const session=()=>db.prepare('SELECT * FROM owner_session WHERE id=1').get()
  const get=(path,cookie='',headers={},body)=>service(new Request(origin+path,{
    method:body?'POST':'GET',headers:{Cookie:cookie,...headers},body
  }),env,{})
  const post=(action,cookie='',data={revision:row().revision},headers={})=>
    get('/owner/'+action,cookie,{Origin:origin,'Content-Type':'application/json',...headers},JSON.stringify(data))
  const signin=()=>post('signin','',{intent:'signin'})
  const logout=cookie=>post('logout',cookie,{intent:'logout'})
  async function begin(admin='') {
    const response=await (admin?post('connect',admin):signin())
    assert.equal(response.status,200)
    const {url}=await response.json()
    const parsed=new URL(url)
    assert.equal(parsed.origin,auth)
    assert.ok(!url.includes(secret))
    const params=parsed.searchParams
    assert.equal(params.get('redirect_uri'),origin+'/owner/callback')
    assert.equal(params.get('scope'),admin?'openid profile email fixture-only':'openid profile email')
    assert.equal(params.get('response_type'),'code')
    assert.equal(params.get('code_challenge_method'),'S256')
    assert.match(params.get('nonce'),/^[\w-]{43}$/)
    const cookie=cookieFor(response,flowCookie)
    assert.match(cookie,/Path=\/; Secure; HttpOnly; SameSite=Lax; Max-Age=600$/)
    return async (browser=admin,extra='&code=fixture-code',flow=cookie.split(';')[0])=>{
      state.nonce=params.get('nonce')
      state.challenge=params.get('code_challenge')
      const done=await get('/owner/callback?state='+params.get('state')+extra,[browser,flow].filter(Boolean).join('; '))
      assert.equal(done.status,303)
      assert.match(done.headers.get('Cache-Control'),/no-store/)
      assert.equal(done.headers.get('Referrer-Policy'),'no-referrer')
      cleared(done,flowCookie)
      return done
    }
  }
  async function login() {
    const result=await (await begin())()
    assert.equal(result.headers.get('Location'),'/')
    const cookie=cookieFor(result,adminCookie)
    assert.match(cookie,/Path=\/; Secure; HttpOnly; SameSite=Lax; Max-Age=3600$/)
    const pair=cookie.split(';')[0]
    assert.equal(session().session_hash,await digest(pair.slice(adminCookie.length)))
    return pair
  }
  const denied=result=>{
    assert.equal(result.headers.get('Location'),'/?signin=failed')
    assert.equal(cookieFor(result,adminCookie),undefined)
  }
  return {env,state,db,row,session,get,post,signin,logout,begin,login,denied}
}

test('direct sign-in requires configuration, valid browser intent and same origin, and never falls back to Access',async t=>{
  const {get,post,env,state,signin}=await directOwner(t)
  const cfAssertion={'Cf-Access-Jwt-Assertion':assertion}
  assert.equal((await get('/owner/status','',cfAssertion)).status,403)
  assert.equal((await post('pair','',{},cfAssertion)).status,403)
  for(const key of ['SIWC_CLIENT_ID','SIWC_CLIENT_AUTH','SIWC_CLIENT_SECRET','OWNER_SEAL_KEY','OWNER_EMAIL']) {
    const original=env[key]
    delete env[key]
    const html=await (await get('/','',cfAssertion)).text()
    assert.doesNotMatch(html,/data-oai-siwc-button|id="logout"/)
    assert.match(html,/id="refresh"/)
    assert.equal((await signin()).status,503)
    env[key]=original
  }
  for(const header of [{Origin:'https://elsewhere.test'},{Origin:''},{'Sec-Fetch-Site':'cross-site'},{'Content-Type':'text/plain'}])
    assert.equal((await post('signin','',{intent:'signin'},header)).status,400)
  assert.equal((await post('signin','',{intent:'logout'})).status,400)
  assert.equal((await get('/owner/signin')).status,403)
  const page=await get('/?signin=failed')
  assert.match(page.headers.get('Content-Security-Policy'),/frame-ancestors 'none'/)
  assert.match(page.headers.get('Cache-Control'),/no-store/)
  const html=await page.text()
  assert.match(html,/data-oai-siwc-button/)
  assert.doesNotMatch(html,/id="logout"/)
  assert(!html.includes(secret) && !html.includes(cf.email))
  new Script(html.match(/<script nonce="[^"]+">([\s\S]+)<\/script>/)[1])
  assert.equal(state.calls.length,0)
})

test('direct public client accepts identity alone, never stores a model grant or sends billable requests',async t=>{
  const {env,get,post,state,login,row,session}=await directOwner(t)
  for(const key of ['SIWC_CLIENT_SECRET','SIWC_PLAN_SCOPES','SIWC_APPROVED_PROFILE','ACCESS_AUD','ACCESS_TEAM_DOMAIN']) delete env[key]
  env.SIWC_CLIENT_AUTH='none'
  state.tokens={access_token:undefined,token_type:undefined,expires_in:undefined,scope:undefined}
  const cookie=await login()
  const page=await (await get('/',cookie)).text()
  assert.match(page,/id="logout"/)
  const status=await (await get('/owner/status',cookie)).json()
  assert.equal(status.configured,false)
  assert.equal(status.connected,false)
  assert.equal(status.usage.used,0)
  assert.equal((await post('connect',cookie)).status,503)
  assert.equal(row().sealed,null)
  assert.equal(await getActiveProvider(env),null)
  assert.ok(state.calls.every(url=>url.startsWith(auth+'/')))
  const visible=page+JSON.stringify([status,session()])
  for(const value of [secret,token,cf.email,'pilot-user',cookie.slice(adminCookie.length)]) assert.ok(!visible.includes(value))
})

test('direct subject pin rejects changed accounts, nonce, wrong email and replay even after logout',async t=>{
  const {state,begin,session,denied,login,logout,db}=await directOwner(t)
  for(const info of [{email:'other@example.test'},{email_verified:false},{email_verified:'true'},{nonce:'foreign'},{sub:''}]) {
    state.info=info
    denied(await (await begin())())
    assert.equal(session(),undefined)
  }
  state.info={}
  const failed=await begin()
  denied(await failed('','&error=access_denied'))
  denied(await failed())
  const finish=await begin()
  denied(await finish('','&code=x',flowCookie+random()))
  const success=await finish()
  assert.equal(success.headers.get('Location'),'/')
  const admin=cookieFor(success,adminCookie).split(';')[0]
  const pin=session().subject
  assert.equal(pin,await digest(JSON.stringify([auth,'oaiapp_fixture','pilot-user'])))
  denied(await finish())
  db.exec(schema)
  assert.equal(session().subject,pin)
  await logout(admin)
  state.info={sub:'different-user-same-email'}
  denied(await (await begin())())
  assert.equal(session().session_hash,null)
  assert.equal(session().subject,pin)
  state.info={email:cf.email.toUpperCase()}
  assert.notEqual(await login(),admin)
})

test('direct session rotates, expires and protects the console, pairing, diagnostics and logout',async t=>{
  const {get,post,login,logout,session,db,env}=await directOwner(t)
  const first=await login(),current=await login()
  assert.notEqual(first,current)
  for(const invalid of ['',first,current+'; '+current,adminCookie+random()]) {
    assert.equal((await get('/owner/status',invalid)).status,403)
    assert.equal((await get('/owner/receipt',invalid)).status,403)
    assert.equal((await post('pair',invalid,{})).status,403)
    assert.equal((await post('connect',invalid)).status,403)
  }
  for(const changed of [{OWNER_SEAL_KEY:random()},{SIWC_CLIENT_ID:'changed'},{OWNER_EMAIL:'changed@example.test'},
    {OWNER_ORIGIN:'https://another.example.test'},{OWNER_AUTH:'unknown'}]) {
    const url=changed.OWNER_ORIGIN??origin
    assert.equal(await isOwner(new Request(url+'/',{headers:{Cookie:current}}),{...env,...changed}),false)
  }
  assert.equal((await post('logout',current,{intent:'logout'},{Origin:'https://other.test'})).status,400)
  assert.equal((await post('logout',current,{intent:'signin'})).status,400)
  await logout(first)
  assert.equal((await get('/owner/status',current)).status,200)
  assert.equal((await get('/owner/receipt',current)).status,200)
  assert.equal((await post('pair',current,{})).status,200)
  assert.equal((await post('unpair',current,{})).status,200)
  db.exec('UPDATE owner_session SET expires=unixepoch()')
  assert.equal((await get('/owner/status',current)).status,403)
  assert.match(await (await get('/',current)).text(),/data-oai-siwc-button/)
  cleared(await logout(current),adminCookie)
  const fresh=await login()
  cleared(await logout(fresh),adminCookie)
  assert.equal(session().session_hash,null)
  assert.equal((await get('/owner/status',fresh)).status,403)
})

test('direct model consent requires a live matching browser and identity, and remains inactive until verified and resumed',async t=>{
  const {login,begin,post,denied,state,row,env}=await directOwner(t)
  const admin=await login()
  assert.equal(row().sealed,null)
  const calls=state.calls.length
  denied(await (await begin(admin))(''))
  assert.equal(state.calls.slice(calls).filter(url=>url===auth+'/token').length,0)
  state.info={sub:'other-same-address'}
  denied(await (await begin(admin))())
  assert.equal(row().sealed,null)
  state.info={}
  const connect=await begin(admin)
  assert.equal((await connect()).headers.get('Location'),'/?signin=ok')
  denied(await connect())
  assert.ok(row().sealed)
  assert.equal(await getActiveProvider(env),null)
  assert.equal((await post('verify',admin,{revision:row().revision,model})).status,200)
  assert.equal((await post('resume',admin)).status,200)
  assert.ok(await getActiveProvider(env))
  assert.equal((await post('disconnect',admin)).status,200)
  assert.equal(await getActiveProvider(env),null)
  assert.equal((await (await begin(admin))()).headers.get('Location'),'/?signin=ok')
  assert.equal(row().verified,null)
  assert.equal(row().enabled,0)
})

test('direct pending logins cannot exhaust the reserved plan slots, and expired flows are reclaimed',async t=>{
  const {login,signin,post,db}=await directOwner(t)
  const cookie=await login()
  const count=()=>db.prepare('SELECT count(*) n FROM owner_flow').get().n
  for(let i=0;i<24;i++) assert.equal((await signin()).status,200)
  assert.equal((await signin()).status,503)
  assert.equal(count(),24)
  for(let i=0;i<8;i++) assert.equal((await post('connect',cookie)).status,200)
  assert.equal((await post('connect',cookie)).status,503)
  assert.equal(count(),32)
  db.exec('UPDATE owner_flow SET expires=unixepoch()-1')
  assert.equal((await signin()).status,200)
  assert.equal(count(),1)
})

test('direct logout clears both cookies and blocks unfinished consent in a replacement session',async t=>{
  const {login,logout,begin,denied,row}=await directOwner(t)
  const admin=await login()
  const unfinished=await begin(admin)
  const response=await logout(admin)
  const replacement=await login()
  denied(await unfinished(replacement))
  assert.equal(row().sealed,null)
  cleared(response,adminCookie)
  cleared(response,flowCookie)
})

test('direct logout during catalogue lookup prevents dispatch of a pending verification',async t=>{
  const {login,logout,state,post,begin,row,db}=await directOwner(t)
  const admin=await login()
  assert.equal((await (await begin(admin))()).headers.get('Location'),'/?signin=ok')
  state.beforeCatalogue=()=>logout(admin)
  const response=await post('verify',admin,{revision:row().revision,model})
  assert.equal(state.calls.filter(url=>url.endsWith('/responses')).length,0)
  assert.equal(db.prepare('SELECT COALESCE(sum(used),0) n FROM ai_generation_budget').get().n,0)
  assert.equal(row().verified,null)
  assert.ok([403,409].includes(response.status))
})

test('direct browser rotation during catalogue lookup denies an in-flight resume',async t=>{
  const {login,state,post,begin,row}=await directOwner(t)
  const admin=await login()
  assert.equal((await (await begin(admin))()).headers.get('Location'),'/?signin=ok')
  assert.equal((await post('verify',admin,{revision:row().revision,model})).status,200)
  state.beforeCatalogue=()=>login()
  const response=await post('resume',admin)
  assert.equal(row().enabled,0)
  assert.ok([403,409].includes(response.status))
})

test('direct confidential client uses Basic auth alone for both token exchanges and revocation',async t=>{
  const {env,state,login,post,begin,denied}=await directOwner(t)
  env.SIWC_CLIENT_AUTH='client_secret_basic'
  env.SIWC_CLIENT_SECRET='test :/+#&=%'
  env.SIWC_OWNER_EMAIL='planowner@example.test'
  state.metadata.token_endpoint_auth_methods_supported=['client_secret_basic']
  denied(await (await begin())())
  state.info={email:'PlanOwner@example.test'}
  const admin=await login()
  assert.equal((await (await begin(admin))()).headers.get('Location'),'/?signin=ok')
  assert.equal((await (await post('disconnect',admin)).json()).revoked,true)
  assert.equal(state.calls.filter(url=>url===auth+'/token').length,3)
  assert.equal(state.calls.filter(url=>url===auth+'/revoke').length,1)
})

test('direct consent is bound to its original admin session before authorization code exchange',async t=>{
  const {login,begin,state,denied,row}=await directOwner(t)
  const original=await login()
  const pending=await begin(original)
  const next=await login()
  const before=state.calls.length
  denied(await pending(next))
  assert.equal(state.calls.length,before)
  assert.equal(row().sealed,null)
})

test('direct logout during the model probe discards its result without a second generation',async t=>{
  const {login,logout,state,post,begin,row}=await directOwner(t)
  const admin=await login()
  assert.equal((await (await begin(admin))()).headers.get('Location'),'/?signin=ok')
  state.beforeResponse=()=>logout(admin)
  const result=await post('verify',admin,{revision:row().revision,model})
  assert.ok([403,409].includes(result.status))
  assert.equal(row().verified,null)
  assert.equal(state.calls.filter(url=>url.endsWith('/responses')).length,1)
})

test('direct status cannot disclose models or diagnostics to a session revoked during the live catalogue read',async t=>{
  const {login,logout,state,get,begin}=await directOwner(t)
  const admin=await login()
  assert.equal((await (await begin(admin))()).headers.get('Location'),'/?signin=ok')
  state.beforeCatalogue=()=>logout(admin)
  const result=await get('/owner/status',admin)
  assert.ok([403,409].includes(result.status))
  assert.doesNotMatch(await result.text(),/models|usage|pilot/)
})

test('manual Kepler check returns availability only, never catalogue rows or model traffic',async t=>{
  const {env,call,post,state}=await setup(t)
  env.KEPLER_HOST='kepler-pilot.iumrah.app'
  const reads=[]
  env.KEPLER={async fetch(request){
    const city=new URL(request.url).searchParams.get('city')
    assert.equal(request.method,'GET')
    assert.ok(!request.headers.has('Authorization') && !request.headers.has('Cookie'))
    reads.push(city)
    return Response.json({hotels:city==='Makkah'?[{id:'example',name:'Hidden record',status:'published',city}]:[]},
      {headers:{'x-iumrah-api':'ios-rust-2.1'}})
  }}
  assert.equal((await call('/owner/status')).status,200)
  assert.equal(reads.length,0)
  assert.equal((await post('inventory',{}, {Origin:'https://other.test'})).status,400)
  assert.equal((await call('/owner/inventory')).status,404)
  assert.equal(reads.length,0)
  const check=await post('inventory')
  assert.equal(check.status,200)
  assert.deepEqual(await check.json(),{Makkah:'available',Madinah:'empty'})
  assert.deepEqual(reads,['Makkah','Madinah'])
  env.KEPLER={async fetch(){return new Response(null,{status:503})}}
  assert.deepEqual(await (await post('inventory')).json(),{Makkah:'unavailable',Madinah:'unavailable'})
  assert.ok(!state.calls.some(x=>x.includes('openai.com')))
})
