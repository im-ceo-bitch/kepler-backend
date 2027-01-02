// node tests/approval-local.cjs <wrangler-dry-run-directory> <compiled-kepler-directory>
// Exercise both compiled workers, including their Rust/Wasm and disposable D1 databases.
// Access, OIDC and the provider are local test doubles. Never follow redirects or forward traffic.
const {Miniflare}=require('miniflare')
const {readFileSync,readdirSync}=require('node:fs')
const {generateKeyPairSync,sign,createHash,randomBytes,randomUUID}=require('node:crypto')
const path=require('node:path')
const assert=require('node:assert/strict')
const local=require('./kepler-local.cjs')
const root=path.join(__dirname,'..')
const out=path.resolve(process.argv[2]), kepler=path.resolve(process.argv[3])
const settings=JSON.parse(readFileSync(path.join(root,'wrangler.example.jsonc'),'utf8'))
const random=()=>randomBytes(32).toString('base64url')
const now=()=>Math.floor(Date.now()/1000)
const env={...settings.vars,PILOT_DAILY_MODEL_CALLS:'6',PILOT_VOICE_MODE:'device-text-v1',OWNER_EMAIL:'owner@example.test',ACCESS_AUD:'pilot',
  ACCESS_TEAM_DOMAIN:'example.cloudflareaccess.com',OWNER_SEAL_KEY:random(),
  SIWC_CLIENT_ID:'oaiapp_fixture',SIWC_CLIENT_AUTH:'client_secret_post',SIWC_CLIENT_SECRET:random(),
  SIWC_APPROVED_PROFILE:'hosted-plan-responses-v1',SIWC_PLAN_SCOPES:'fixture-only'}
const access='https://'+env.ACCESS_TEAM_DOMAIN, issuer='https://auth.openai.com', api='https://api.openai.com/v1'
const origin=env.OWNER_ORIGIN, token=random(), model='fixture-selected'
const travelSeed=require('./travel-seed.cjs')
const sampleTime=Date.now(), tripQuery=travelSeed.query(sampleTime)
const requestTrip='Из Ташкента в Мекку и Медину на троих, с поездом, без пересадок. Один номер. Вылет '+tripQuery.start+', обратно '+tripQuery.end+'. Медина 2 ночи.'
const changeLimit='Бюджет на всех 4000 долларов.'
const prompt='Покажите отели в Медине', answer='В Медине есть Demo · Noor.'
const tool={type:'function_call',namespace:'iumrah',id:'fc_test',call_id:'call_madinah',name:'search_hotels',
  arguments:JSON.stringify({city:'Madinah',query:null}),status:'completed'}
const state={calls:[],revoked:false,exchanged:false}

function signer(kid) {
  const {privateKey,publicKey}=generateKeyPairSync('rsa',{modulusLength:2048})
  const encode=value=>Buffer.from(JSON.stringify(value)).toString('base64url')
  return {jwk:{...publicKey.export({format:'jwk'}),kid},jwt(claims) {
    const body=encode({alg:'RS256',kid})+'.'+encode({iat:now(),exp:now()+600,sub:'fixture-user',...claims})
    return body+'.'+sign('RSA-SHA256',Buffer.from(body),privateKey).toString('base64url')
  }}
}
const edge=signer('access'), oauth=signer('oauth')
const assertion=edge.jwt({iss:access,email:env.OWNER_EMAIL,type:'app',aud:[env.ACCESS_AUD]})

function sse(item,text) {
  const response={id:'resp_'+state.calls.length,model}
  const events=[{type:'response.created',response}]
  if (text) {
    events.push({type:'response.output_item.added',output_index:0,item:{...item,status:'in_progress',content:[]}},
      {type:'response.output_text.delta',output_index:0,item_id:item.id,delta:text})
  }
  events.push({type:'response.completed',response:{...response,status:'completed',output:[item]}})
  return new Response(events.map(e=>'data: '+JSON.stringify(e)+'\r\n\r\n').join(''),
    {headers:{'content-type':'text/event-stream; charset=utf-8'}})
}
const message=text=>sse({type:'message',role:'assistant',phase:'final_answer',id:'msg_test',status:'completed',
  content:[{type:'output_text',text}]},text)

function respond(body) {
  assert.equal(body.model,model)
  assert.equal(body.stream,true)
  assert.equal(body.store,false)
  if (state.calls.length===5) {
    assert.deepEqual(body.tools[0].tools.map(t=>t.name),['search_hotels','plan_trip','suggest_action'])
    assert.equal(body.parallel_tool_calls,false)
    assert.equal(body.tools[0].tools[2].strict,true)
    assert.doesNotMatch(JSON.stringify(body),/receiptId|draftId|offerId|bookingID|pilot-pair/)
    state.calls.push('suggest')
    return sse({type:'function_call',namespace:'iumrah',name:'suggest_action',call_id:'sample05',arguments:JSON.stringify({kind:'trips'})})
  }
  if (state.calls.length>=3) {
    assert.equal(body.tools[0].tools.length,2)
    const plan=body.tools[0].tools[1]
    assert.equal(plan.name,'plan_trip')
    assert.equal(plan.strict,true)
    assert.equal(plan.parameters.additionalProperties,false)
    const update=state.calls.length===4
    assert.equal(body.input.at(-1).content,update?changeLimit:requestTrip)
    assert.equal(body.input.at(-1).role,'user')
    if(update){
      assert.ok(body.instructions.includes(tripQuery.start))
      assert.doesNotMatch(body.instructions,/draftId|supplierCost|totalCents|pilot-pair/)
    }
    const empty=Object.fromEntries(plan.parameters.required.map(k=>[k,null]))
    const args={...empty,...(update?{budgetUsd:4000,budgetScope:'group'}:tripQuery)}
    state.calls.push(update?'budget':'plan')
    return sse({type:'function_call',namespace:'iumrah',name:plan.name,call_id:'sample03',arguments:JSON.stringify(args)})
  }
  if (state.calls.length<2) {
    assert.equal(body.tools[0].tools.length,state.calls.length===0?3:1)
    if (!state.calls.length) assert.equal(body.tools[0].tools[2].name,'suggest_action')
    assert.equal(body.tools[0].tools[0].name,tool.name)
    assert.equal(body.tools[0].tools[0].strict,true)
    assert.equal(body.parallel_tool_calls,false)
    const verify=state.calls.length===0
    assert.deepEqual(body.input,[{role:'user',content:verify?'Reply with only OK.':prompt}])
    state.calls.push(verify?'verify':'search')
    return verify?message('OK'):sse(tool)
  }
  assert.equal(state.calls.length,2)
  assert.deepEqual(body.input.slice(0,-1),[{role:'user',content:prompt},tool])
  const result=body.input.at(-1)
  assert.equal(result.type,'function_call_output')
  assert.equal(result.call_id,tool.call_id)
  // The model sees only the projected facts, while the device receives the ID for navigation.
  assert.deepEqual(JSON.parse(result.output),{source:'Kepler',city:'Madinah',
    rows:[{city:'Madinah',name:'Demo · Noor',stars:5}]})
  state.calls.push('summary')
  return message(answer)
}

async function upstream(request) {
  const {url,method}=request
  if (url===access+'/cdn-cgi/access/certs') return Response.json({keys:[edge.jwk]})
  if (url===issuer+'/jwks') return Response.json({keys:[oauth.jwk]})
  if (url===issuer+'/.well-known/openid-configuration') return Response.json({issuer,
    authorization_endpoint:issuer+'/authorize',token_endpoint:issuer+'/token',
    jwks_uri:issuer+'/jwks',revocation_endpoint:issuer+'/revoke'})
  if (url===issuer+'/token'||url===issuer+'/revoke') {
    assert.equal(method,'POST')
    const form=new URLSearchParams(await request.text())
    assert.equal(form.get('client_secret'),env.SIWC_CLIENT_SECRET)
    assert.equal(form.get('client_id'),env.SIWC_CLIENT_ID)
    if (url===issuer+'/revoke') {
      assert.equal(form.get('token'),token)
      assert.equal(state.revoked,false)
      state.revoked=true
      return new Response(null,{status:200})
    }
    assert.equal(state.exchanged,false)
    assert.equal(form.get('code'),'fixture-code')
    assert.equal(form.get('redirect_uri'),origin+'/owner/callback')
    assert.equal(createHash('sha256').update(form.get('code_verifier')).digest('base64url'),state.challenge)
    state.exchanged=true
    return Response.json({id_token:oauth.jwt({iss:issuer,nonce:state.nonce,aud:env.SIWC_CLIENT_ID,
      email:env.OWNER_EMAIL,email_verified:true}),
      access_token:token,expires_in:1800,scope:'openid profile email fixture-only',token_type:'Bearer'})
  }
  assert.ok(state.exchanged && !state.revoked)
  assert.equal(request.headers.get('authorization'),'Bearer '+token)
  if (url===api+'/models' && method==='GET') return Response.json({models:[
    {visibility:'hide',slug:'hidden'},{visibility:'list',slug:'fixture-first'},
    {visibility:'list',slug:model,display_name:'Selected'}]})
  if (url===api+'/responses' && method==='POST') return respond(await request.json())
  assert.fail('unexpected outbound request')
}

const gateway={
  name:'gateway',compatibilityDate:settings.compatibility_date,compatibilityFlags:settings.compatibility_flags,
  modulesRoot:out,
  modules:[{path:path.join(out,'index.js'),type:'ESModule'},...readdirSync(out)
    .filter(f=>f.endsWith('.wasm')).map(f=>({path:path.join(out,f),type:'CompiledWasm'}))],
  bindings:env,d1Databases:['AI_DB'],serviceBindings:{KEPLER:'kepler'},
  async outboundService(request) {
    try { return await upstream(request) }
    catch (error) { state.failure??=error; return new Response(null,{status:502}) }
  }
}
const mf=new Miniflare({workers:[gateway,local.worker(kepler)]})

async function request(url,data,headers={},status=200) {
  const res=await mf.dispatchFetch(url,{redirect:'manual',headers:{...headers,
    ...(data?{'Content-Type':'application/json'}:{})},method:data?'POST':'GET',body:JSON.stringify(data)})
  const text=await res.text()
  if (state.failure) throw state.failure
  assert.equal(res.status,status,new URL(url).pathname+' status '+res.status)
  return {headers:res.headers,text}
}
const owner=(p,data,headers={},status)=>request(origin+p,data,{'Cf-Access-Jwt-Assertion':assertion,
  ...(data?{Origin:origin}:{}),...headers},status)
const action=async(name,data)=>JSON.parse((await owner('/owner/'+name,data)).text)
const device=(name,data,grant,status)=>request(env.PILOT_ORIGIN+'/v1/'+name,data,
  grant?{Authorization:'Bearer '+grant}:{},status)

async function run() {
  delete process.env.PILOT_TEST_EXPORT
  await local.populate(mf,kepler)
  const db=await mf.getD1Database('AI_DB','gateway')
  for (const file of ['schema.sql','owner/schema.sql']) {
    const queries=readFileSync(path.join(root,file),'utf8').replace(/^--.*$/gm,'').split(';').filter(q=>q.trim())
    await db.batch(queries.map(q=>db.prepare(q)))
  }
  await request(origin+'/',undefined,{},403)
  const other=edge.jwt({iss:access,email:'other@example.test',type:'app',aud:[env.ACCESS_AUD]})
  await request(origin+'/',undefined,{'Cf-Access-Jwt-Assertion':other},403)
  assert.match((await owner('/')).headers.get('content-type'),/text\/html/)
  const initial=await action('status')
  assert.ok(initial.configured && !initial.connected)
  const start=await owner('/owner/connect',{revision:initial.revision})
  const authorization=new URL(JSON.parse(start.text).url)
  assert.equal(authorization.origin+authorization.pathname,issuer+'/authorize')
  const params=authorization.searchParams
  assert.equal(params.get('code_challenge_method'),'S256')
  assert.equal(params.get('scope'),'openid profile email fixture-only')
  state.nonce=params.get('nonce')
  state.challenge=params.get('code_challenge')
  assert.ok(state.nonce && state.challenge && params.get('state'))
  const Cookie=start.headers.get('set-cookie').split(';')[0]
  const callback=await owner('/owner/callback?'+new URLSearchParams({state:params.get('state'),code:'fixture-code'}),
    undefined,{Cookie},303)
  assert.equal(new URL(callback.headers.get('location'),origin).href,origin+'/?signin=ok')
  const {sealed}=await db.prepare('SELECT sealed FROM owner_config WHERE id=1').first()
  assert.ok(sealed && !sealed.includes(token))
  const connected=await action('status')
  assert.ok(connected.connected && !connected.enabled)
  assert.deepEqual(connected.models.map(m=>m.id),['fixture-first',model])
  const verified=await action('verify',{revision:connected.revision,model})
  assert.equal((await action('status')).enabled,false)
  const active=await action('resume',{revision:verified.revision})
  const status=await action('status')
  assert.ok(status.enabled && status.model===model && status.revision===active.revision)
  assert.deepEqual(await action('receipt'),{receipt:null})
  const {code}=await action('pair',{})
  const {token:grant}=JSON.parse((await device('pair',{code})).text)
  assert.ok(grant && grant!==token)
  await device('pair',{code},null,401)
  assert.deepEqual(JSON.parse((await device('session',{},grant)).text),{modelReady:true})
  const hello=()=>device('voice/session',{v:1},grant).then(r=>JSON.parse(r.text))
  assert.deepEqual(await hello(),{v:1,transport:'device-text-v1',revision:active.revision,realtime:false,reason:null})
  const spoken=(data,status=200,revision=active.revision)=>request(env.PILOT_ORIGIN+'/v1/voice/turn',data,
    {Authorization:'Bearer '+grant,'X-Iumrah-Voice-Revision':String(revision)},status)
  await device('voice/session',{v:1,model:'foreign'},grant,400)
  await device('voice/session',{v:1},null,401)
  const turn={v:1,mode:'chat',runId:randomUUID(),locale:'ru',messages:[{role:'user',text:prompt}]}
  const started=now()
  await spoken(turn,409,active.revision+1)
  await device('voice/turn',turn,grant,409)
  await spoken({...turn,audio:'not permitted'},400)
  await spoken({...turn,travel:{v:1,render:1,query:tripQuery}},400)
  const result=await device('turn',turn,grant)
  assert.match(result.headers.get('content-type'),/application\/x-ndjson/)
  const frames=result.text.trim().split('\n').map(JSON.parse)
  assert.deepEqual(frames.map(f=>f.type),['start','search','hotels','delta','done'])
  assert.ok(frames.every((f,i)=>f.v===1 && f.runId===turn.runId && f.seq===i+1))
  assert.deepEqual(frames[2].hotels,[{id:'pilot-noor',city:'Madinah',name:'Demo · Noor',stars:5}])
  assert.equal(frames[3].text,answer)
  for (const secret of [token,grant,model,tool.call_id,env.SIWC_CLIENT_SECRET]) assert.ok(!result.text.includes(secret))
  await request(origin+'/owner/receipt',undefined,{Authorization:'Bearer '+grant},403)
  const {receipt}=await action('receipt')
  assert.ok(receipt)
  const {firstTextMs,elapsedMs,completedAt}=receipt
  assert.deepEqual(receipt,{model,revision:active.revision,cards:1,firstTextMs,elapsedMs,
    runSuffix:turn.runId.slice(-8),completedAt})
  assert.ok([firstTextMs,elapsedMs,completedAt].every(Number.isSafeInteger))
  assert.ok(firstTextMs>=0 && firstTextMs<=elapsedMs && completedAt>=started && completedAt<=now())

  // Same public hotel identifiers already exist in the base pilot. Load
  // only test categories, published fares and dated rates for this local DB.
  const hotels=await mf.getD1Database('PILOT_HOTELS_DB','kepler')
  await hotels.batch(travelSeed.seedSQL(sampleTime).filter(s=>!s.startsWith('INSERT INTO hotels ')).map(s=>hotels.prepare(s)))
  let previous
  for(const [text,status,rev] of [[requestTrip,'ready',1],[changeLimit,'overBudget',2]]){
    const input={...turn,runId:randomUUID(),messages:[{role:'user',text}],
      travel:{v:1,render:1,context:previous?.context}}
    const reply=rev===1?await device('turn',input,grant):await spoken(input)
    const stream=reply.text.trim().split('\n').map(JSON.parse)
    assert.deepEqual(stream.map(x=>x.type),['start','search','travel','delta','done'])
    const next=stream[2].travel
    assert.equal(next.status,status)
    assert.equal(next.revision,rev)
    assert.equal(next.rich.v,1)
    assert.equal(next.rich.revision,rev)
    assert.equal(next.rich.draftId,JSON.parse(next.context).draftId)
    assert.equal(next.rich.items[0].id,next.offers[0].id)
    assert.equal(next.rich.items[0].lines.reduce((sum,x)=>sum+x.cents,0),next.offers[0].totalCents)
    assert.equal(next.offers[0].totalCents,489000)
    assert.equal(next.offers[0].start,tripQuery.start)
    if(previous){
      assert.equal(JSON.parse(next.context).draftId,JSON.parse(previous.context).draftId)
      assert.equal(next.offers.length,1)
      assert.ok(stream[3].text.includes('890 USD'))
    }
    previous=next
  }
  console.log('PASS simulated plan_trip → real Kepler test inventory and Rust pricing → same draft and whole-party budget correction')
  const control={...turn,runId:randomUUID(),messages:[{role:'user',text:'Покажи мои поездки'}],
    travel:{v:1,render:1,controls:1,context:previous.context}}
  const reply=await spoken(control)
  const flow=reply.text.trim().split('\n').map(JSON.parse)
  assert.deepEqual(flow.map(x=>x.type),['start','search','action','delta','done'])
  assert.deepEqual(flow[2].action,{v:1,kind:'trips'})
  assert.equal((await db.prepare('SELECT COUNT(*) as n FROM ai_booking_operations').first()).n,0)
  assert.equal((await db.prepare('SELECT COUNT(*) as n FROM ai_travel_drafts').first()).n,2)
  console.log('PASS simulated suggest_action → opt-in Rust commands on Workerd, no draft or booking write')
  const spent=(await action('status')).usage
  assert.equal(spent.used,6)
  assert.equal(spent.limit,6)
  assert.deepEqual(JSON.parse((await device('session',{},grant)).text),{modelReady:false})
  assert.deepEqual(await hello(),{v:1,transport:'off',revision:null,realtime:false,reason:'provider_off'})
  const limited=await spoken({...turn,runId:randomUUID()})
  const refused=limited.text.trim().split('\n').map(JSON.parse)
  assert.deepEqual(refused.map(e=>e.type),['start','error'])
  assert.equal(refused.at(-1).code,'limit')
  const paused=await action('pause',{revision:active.revision})
  assert.deepEqual(await action('receipt'),{receipt:null})
  assert.deepEqual(await hello(),{v:1,transport:'off',revision:null,realtime:false,reason:'provider_off'})
  await spoken({...turn,runId:randomUUID()},503)
  console.log('PASS authenticated text-only speech bridge, strict opt-in and revision pin, same draft across channels, paused model and rejected audio')
  const blocked=await device('turn',{...turn,runId:randomUUID()},grant,503)
  assert.equal(JSON.parse(blocked.text).error,'provider_off')
  assert.deepEqual(await action('disconnect',{revision:paused.revision}),{ok:true,revoked:true})
  assert.ok(state.revoked)
  assert.equal((await action('status')).stored,false)
  assert.deepEqual(state.calls,['verify','search','summary','plan','budget','suggest'])
  await device('leave',{},grant)
  await device('session',{},grant,401)
  await device('voice/session',{v:1},grant,401)
  assert.deepEqual((await action('status')).usage,spent)
  console.log('PASS one atomic UTC allowance for owner verification, text, voice and tool follow-up, preserved on disconnect and leave')
  for (const table of ['owner_flow','ai_travel_drafts','ai_devices','ai_runs','ai_receipts'])
    assert.equal((await db.prepare('SELECT COUNT(*) AS n FROM '+table).first()).n,0)
  console.log('PASS local workerd + D1, simulated Access/OIDC/provider, selected model, verify/resume, pairing, Madinah Rust card, tool summary, owner receipt, pause/revoke/leave')
}
run().finally(()=>mf.dispose()).catch(e=>{console.error(e);process.exitCode=1})
