// Offline integration against the exact deployable bundle. All outbound requests
// are intercepted in-process, including the simulated OpenAI discovery server.
const {Miniflare, Response}=require('miniflare')
const {resolve}=require('node:path')
const fs=require('node:fs')
const crypto=require('node:crypto')
const assert=require('node:assert/strict')
const root=resolve(process.argv[2])
const cfg=JSON.parse(fs.readFileSync(resolve(__dirname,'../wrangler.superadmin.jsonc')))
const {OWNER_ORIGIN:owner,PILOT_ORIGIN:pilot}=cfg.vars
const issuer='https://auth.openai.com', id='oaiapp_local', email='owner@example.test'
const {privateKey,publicKey}=crypto.generateKeyPairSync('rsa',{modulusLength:2048})
const encode=x=>Buffer.from(JSON.stringify(x)).toString('base64url')
const auth=crypto.randomBytes(32).toString('base64url')
const key=crypto.randomBytes(32).toString('base64url')
const jwk={kid:'test',...publicKey.export({format:'jwk'})}
const bearer=crypto.randomBytes(32).toString('base64url'), model='local-model'
let nonce,challenge,plan=false,calls=0,ownerOnly=false,waitForGeneration
const common={
  modulesRoot:root,compatibilityDate:cfg.compatibility_date,compatibilityFlags:cfg.compatibility_flags,
  modules:fs.readdirSync(root).filter(f=>f.endsWith('.wasm')||f==='superadmin.mjs').sort().reverse()
    .map(f=>({type:f.endsWith('.wasm')?'CompiledWasm':'ESModule',path:resolve(root,f)})),
  durableObjects:{PILOT_STORE:{className:'PilotStore',useSQLite:true}},
  async outboundService(r){
    if (r.url===issuer+'/.well-known/openid-configuration') return Response.json({
      issuer,authorization_endpoint:issuer+'/authorize',token_endpoint:issuer+'/token',jwks_uri:issuer+'/keys',
      authorization_response_iss_parameter_supported:true,token_endpoint_auth_methods_supported:['client_secret_basic']})
    if (r.url===issuer+'/keys') return Response.json({keys:[jwk]})
    if (r.url===issuer+'/token'){
      assert.equal(r.headers.get('Authorization'),'Basic '+Buffer.from(id+':'+auth).toString('base64'))
      const body=new URLSearchParams(await r.text())
      assert.equal(body.get('redirect_uri'),owner+'/owner/callback')
      assert(!body.has('client_secret'))
      assert.equal(crypto.createHash('sha256').update(body.get('code_verifier')).digest('base64url'),challenge)
      const now=Math.floor(Date.now()/1000)
      const claims={sub:'demo-sub',iss:issuer,iat:now,exp:now+600,nonce,aud:id,email,email_verified:true}
      const unsigned=encode({alg:'RS256',kid:'test'})+'.'+encode(claims)
      const signed=unsigned+'.'+crypto.sign('sha256',Buffer.from(unsigned),privateKey).toString('base64url')
      return Response.json({id_token:signed,...(plan?{access_token:bearer,expires_in:600,
        scope:'openid profile email local-plan',token_type:'Bearer'}:{})})
    }
    if (r.url.startsWith('https://api.openai.com/v1/')) {
      assert.equal(r.headers.get('Authorization'),'Bearer '+bearer)
      if (r.url.endsWith('/models')) return Response.json({models:[{slug:model,visibility:'list',display_name:'Local only'}]})
      assert(r.url.endsWith('/responses'))
      const data=await r.json()
      assert(data.stream && !data.store && !('max_output_tokens' in data))
      assert.equal(data.tools[0].type,'namespace')
      assert.deepEqual(data.tools[0].tools.map(x=>x.name),ownerOnly && calls>0?['search_hotels']:['search_hotels','plan_trip','suggest_action'])
      if (waitForGeneration) {
        waitForGeneration()
        return new Response(new ReadableStream({start(controller){setTimeout(()=>{try{controller.close()}catch{}},3800)}}),
          {headers:{'content-type':'text/event-stream'}})
      }
      const text=++calls===1?'OK':'Идёт проверка.'
      const response={id:'r'+calls,model}
      const item={type:'message',role:'assistant',phase:'final_answer',status:'completed',id:'a',
        content:[{type:'output_text',text}]}
      const events=[{type:'response.created',response},{type:'response.output_item.added',output_index:0,item},
        {type:'response.output_text.delta',output_index:0,item_id:'a',delta:text},
        {type:'response.completed',response:{...response,status:'completed',output:[item]}}]
      return new Response(events.map(x=>'data: '+JSON.stringify(x)+'\n\n').join(''),{headers:{'content-type':'text/event-stream'}})
    }
    throw Error('Unexpected service request')
  }
}
async function run(registered,approved=false,only=false) {
  plan=false
  calls=0
  ownerOnly=only
  const bindings={...cfg.vars,...(only?{}:{PILOT_OWNER_ONLY:"0"}),OWNER_EMAIL:email,OWNER_SEAL_KEY:key,
    ...(approved?{SIWC_APPROVED_PROFILE:'hosted-plan-responses-v1',SIWC_PLAN_SCOPES:'local-plan'}:{}),
    ...(registered?{SIWC_CLIENT_ID:id,SIWC_CLIENT_AUTH:'client_secret_basic',SIWC_CLIENT_SECRET:auth}:{})}
  const mf=new Miniflare({...common,bindings})
  try {
    const get=(path,cookie='')=>mf.dispatchFetch(owner+path,{redirect:'manual',headers:{Cookie:cookie}})
    const post=(path,body,cookie='',origin=owner)=>mf.dispatchFetch(origin+path,{redirect:'manual',method:'POST',
      body:JSON.stringify(body),headers:{'Content-Type':'application/json',...(origin===owner?{Origin:owner,Cookie:cookie}:{})}})
    const page=await get('/')
    assert.equal(page.status,200)
    const html=await page.text()
    assert(!html.includes(email)&&!html.includes(key)&&!html.includes(auth))
    assert(page.headers.get('Content-Security-Policy').includes("frame-ancestors 'none'"))
    assert.equal(html.includes('Continue with ChatGPT'),registered)
    assert.equal((await get('/owner/status')).status,403)
    assert.equal((await post('/owner/pair',{})).status,403)
    const login=await post('/owner/signin',{intent:'signin'})
    if(!registered){
      assert.equal(login.status,503)
      console.log('PASS isolated worker without registration. Private methods and session denied')
      return
    }
    assert.equal(login.status,200)
    const c=login.headers.get('set-cookie').split(';')[0]
    const url=new URL((await login.json()).url)
    assert.equal(url.origin,issuer)
    nonce=url.searchParams.get('nonce')
    challenge=url.searchParams.get('code_challenge')
    assert.equal(url.searchParams.get('scope'),'openid profile email')
    const path='/owner/callback?code=fixture&iss='+encodeURIComponent(issuer)+'&state='+url.searchParams.get('state')
    const loginResult=await get(path,c)
    assert.equal(loginResult.headers.get('location'),'/')
    const session=loginResult.headers.get('set-cookie').match(/__Host-iumrah-admin=[\w-]{43}/)?.[0]
    assert(session)
    assert.equal((await get(path,c)).headers.get('location'),'/?signin=failed')
    const state=await (await get('/owner/status',session)).json()
    assert.equal(state.enabled,false)
    assert.equal(state.configured,approved)
    let device
    if (only) {
      assert.equal(state.pilot.ownerOnly,true)
      for(const path of ['/owner/pair','/owner/unpair','/owner/receipt'])
        assert.equal((await post(path,{},session)).status,403)
      assert.equal((await post('/v1/pair',{},'',pilot)).status,403)
      assert.equal((await post('/owner/question',{runId:crypto.randomUUID(),revision:0,text:'Hello'})).status,403)
      assert.equal((await post('/owner/question',{runId:crypto.randomUUID(),revision:0,text:'Hello'},session)).status,409)
    } else {
    const pair=await (await post('/owner/pair',{},session)).json()
    assert(pair.code)
    device=await (await post('/v1/pair',{code:pair.code},'',pilot)).json()
    assert(device.token)
    assert.equal((await post('/v1/pair',{code:pair.code},'',pilot)).status,401)
    }
    if (approved) {
      const send=(name,body={})=>mf.dispatchFetch(pilot+'/v1/'+name,{method:'POST',body:JSON.stringify(body),
        headers:{'Content-Type':'application/json',Authorization:'Bearer '+device.token}})
      if(!only) assert.deepEqual(await (await send('session')).json(),{modelReady:false})
      const permission=await post('/owner/connect',{revision:0},session)
      assert.equal(permission.status,200)
      const params=new URL((await permission.json()).url).searchParams
      assert.equal(params.get('scope'),'openid profile email local-plan')
      const cookie=permission.headers.get('set-cookie').split(';')[0]
      plan=true
      challenge=params.get('code_challenge')
      nonce=params.get('nonce')
      const result=await get('/owner/callback?code=plan&iss='+encodeURIComponent(issuer)+'&state='+params.get('state'),session+'; '+cookie)
      assert.equal(result.headers.get('location'),'/?signin=ok')
      const summary=await (await get('/owner/status',session)).json()
      assert(summary.connected && !summary.enabled && !JSON.stringify(summary).includes(bearer))
      assert.equal(calls,0)
      assert.equal((await post('/owner/resume',{revision:1},session)).status,409)
      assert.equal((await post('/owner/verify',{revision:1,model},session)).status,200)
      assert.equal(calls,1)
      if(!only) assert.deepEqual(await (await send('session')).json(),{modelReady:false})
      assert.equal((await post('/owner/resume',{revision:2},session)).status,200)
      if (only) {
        const ask=(text,runId=crypto.randomUUID(),revision=3)=>post('/owner/question',{runId,revision,text},session)
        assert.equal((await ask('Паспорт AB1234567')).status,400)
        assert.equal((await ask('A'.repeat(1201))).status,400)
        assert.equal((await ask('Test',crypto.randomUUID(),2)).status,409)
        assert.equal(calls,1)
        const uuid=crypto.randomUUID()
        const live=await ask('Ответь кратко',uuid)
        assert.equal(live.status,200)
        const body=await live.text()
        assert(!body.includes(bearer) && !body.includes(session) && !body.includes(email))
        assert.deepEqual(body.trim().split('\n').map(JSON.parse),[{type:'delta',text:'Идёт проверка.'},{type:'done'}])
        assert.equal((await ask('Повтор',uuid)).status,429)
        assert.equal(calls,2)
        const next=crypto.randomUUID()
        const dispatched=new Promise(resolve=>{waitForGeneration=resolve})
        const slow=await ask('Второй вопрос',next)
        await dispatched
        assert.equal((await ask('Третий вопрос')).status,429)
        assert.equal((await post('/owner/stop',{runId:next},session)).status,200)
        assert.deepEqual((await slow.text()).trim().split('\n').map(JSON.parse),[{type:'error',code:'cancelled'}])
        waitForGeneration=null
        console.log('PASS owner-only mode: mobile closed, simulated plan, privacy guard, streaming, duplicate and concurrent requests blocked, stop')
      } else {
      assert.deepEqual(await (await send('session')).json(),{modelReady:true})
      const body=await (await send('turn',{v:1,mode:'chat',locale:'ru',runId:crypto.randomUUID(),
        messages:[{role:'user',text:'Проверка'}],travel:{v:1,render:1,controls:1}})).text()
      assert.deepEqual(body.trim().split('\n').map(JSON.parse).map(x=>x.type),['start','delta','done'])
      assert(!body.includes(bearer) && !body.includes(device.token) && body.includes('Идёт проверка.'))
      assert.equal(calls,2)
      }
      assert.equal((await post('/owner/pause',{revision:3},session)).status,200)
      if(!only) assert.deepEqual(await (await send('session')).json(),{modelReady:false})
      assert.equal((await post('/owner/disconnect',{revision:4},session)).status,200)
      if(!only){
      assert.equal((await post('/owner/unpair',{},session)).status,200)
      assert.equal((await send('session')).status,401)
      console.log('PASS SQLite + Wasm + simulated grant and SSE. Approval, test, enable, paired turn, pause, disconnect and revoke')
      }
    }
    assert.equal((await post('/owner/logout',{intent:'logout'},session)).status,200)
    assert.equal((await get('/owner/status',session)).status,403)
    if(!approved) console.log('PASS bundled isolated worker. Local OIDC, client_secret_basic, replay, owner session, no plan, mobile pairing, logout')
  } finally {await mf.dispose()}
}
run(false).then(()=>run(true)).then(()=>run(true,true)).then(()=>run(true,true,true)).catch(e=>{console.error(e);process.exitCode=1})
