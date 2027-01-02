// Run under local Miniflare only. Upstream network denied. Uses the bundled, unmodified default export.
const {Miniflare} = require('miniflare')
const {readFileSync, readdirSync} = require('node:fs')
const path = require('node:path')
const assert = require('node:assert/strict')
const {createHash} = require('node:crypto')
const out=path.resolve(process.argv[2])
const root=path.join(__dirname,'..')
const settings=JSON.parse(readFileSync(path.join(root,'wrangler.example.jsonc'),'utf8'))
const host=settings.vars.PILOT_ORIGIN
const kepler=process.argv[3]
const gateway={
  name:'gateway',
  compatibilityDate:settings.compatibility_date,
  compatibilityFlags:settings.compatibility_flags,
  modulesRoot:out, modules:readdirSync(out).filter(f=>f.endsWith('.js')||f.endsWith('.wasm')).map(f=>({
    path:path.join(out,f),type:f.endsWith('.js')?'ESModule':'CompiledWasm'
  })).sort((a,b)=>b.type.localeCompare(a.type)),
  bindings:settings.vars,d1Databases:['AI_DB'],
  outboundService:()=>new Response(null,{status:403}),
  serviceBindings:{KEPLER:kepler?"kepler":async(req)=>{
    assert.equal(req.headers.has('x-iumrah-pilot'),false)
    assert.equal(req.url,'https://kepler-pilot.iumrah.app/api/catalog/hotels?city=Makkah')
    return Response.json({hotels:[{id:'fixture-3',name:'Demo test',status:'published',city:'Makkah'}]},
      {headers:{'x-iumrah-api':'ios-rust-2.1'}})
  }}
}
const local=require('./kepler-local.cjs')
const probe={
  name:'probe',compatibilityDate:settings.compatibility_date,
  modules:true,scriptPath:path.join(__dirname,'private-probe.mjs'),
  serviceBindings:{PILOT:'gateway'},d1Databases:['AI_DB'],outboundService:()=>new Response(null,{status:403})
}
const mf=new Miniflare({workers:[gateway,...(kepler?[local.worker(kepler),probe]:[])]})
async function run(){
  if(kepler) await local.populate(mf,kepler)
  const db=await mf.getD1Database('AI_DB','gateway')
  for(const f of ['schema.sql','owner/schema.sql']){
    const queries=readFileSync(path.join(root,f),'utf8').replace(/^--.*$/gm,'').split(';').filter(s=>s.trim())
    await db.batch(queries.map(q=>db.prepare(q)))
  }
  const request=(p,body,token)=>mf.dispatchFetch(host+p,{method:'POST',
    headers:{'content-type':'application/json',...(token?{Authorization:'Bearer '+token}:{})},
    body:JSON.stringify(body)})
  assert.equal((await mf.dispatchFetch(settings.vars.OWNER_ORIGIN+'/')).status,403)
  assert.equal((await request('/v1/turn',{})).status,401)
  const id=crypto.randomUUID()
  const code='ABCD-EFGH-JKLM'
  const digest=createHash('sha256').update(code.replaceAll('-','')).digest('base64url')
  await db.prepare('INSERT INTO ai_devices(id,code_hash,expires) VALUES(?,?,unixepoch()+60)').bind(id,digest).run()
  const grant=await request('/v1/pair',{code})
  assert.equal(grant.status,200)
  const {token}=await grant.json()
  assert.deepEqual(await (await request('/v1/voice/session',{v:1},token)).json(),
    {v:1,transport:'off',revision:null,realtime:false,reason:'disabled'})
  assert.equal((await request('/v1/voice/turn',{},token)).status,503)
  console.log('PASS voice disabled by default and Realtime never inferred')
  assert.equal((await request('/v1/pair',{code})).status,401)
  const catalog=(key,extra={},method='GET')=>mf.dispatchFetch('https://'+settings.vars.KEPLER_HOST+'/api/catalog/hotels?city=Makkah',{
    method,headers:{'X-Iumrah-Client':'ios-rust-2.1',...(key?{'X-Iumrah-Pilot':'Bearer '+key}:{}),...extra}
  })
  assert.equal((await catalog()).status,401)
  assert.equal((await catalog('A'.repeat(43))).status,401)
  assert.equal((await catalog(token,{Origin:host})).status,404)
  assert.equal((await catalog(token,{'Authorization':'Bearer '+token})).status,404)
  assert.equal((await catalog(token,{},'POST')).status,404)
  const direct=await catalog(token)
  assert.equal(direct.status,200)
  assert.equal(direct.headers.get('x-iumrah-api'),'ios-rust-2.1')
  assert.equal(direct.headers.get('cache-control'),'private, no-store')
  assert.equal((await direct.json()).hotels.length,kepler?2:1)
  const turn={v:1,runId:crypto.randomUUID(),locale:'ru',mode:'hotels',city:'Makkah'}
  assert.equal((await request('/v1/turn',{...turn,credential:'forbidden'},token)).status,400)
  const response=await request('/v1/turn',turn,token)
  assert.equal(response.status,200)
  const lines=(await response.text()).trim().split('\n').map(JSON.parse)
  assert.deepEqual(lines.map(e=>e.type),['start','search','hotels','done'])
  if(kepler) assert.equal(lines[2].hotels.length,2)
  else assert.equal(lines[2].hotels[0].id,'fixture-3')
  const privateTurn=await request('/v1/turn',{v:1,runId:crypto.randomUUID(),mode:'chat',locale:'ru',messages:[{role:'user',text:'Паспорт AA1234567'}]},token)
  assert.equal(privateTurn.status,400)
  assert.equal((await privateTurn.json()).error,'private_input')
  console.log('PASS companion blocks synthetic document before provider authorization, without storing a run')
  const chat=await request('/v1/turn',{v:1,runId:crypto.randomUUID(),mode:'chat',locale:'ru',messages:[{role:'user',text:'Тест'}]},token)
  assert.equal(chat.status,503)
  assert.equal((await chat.json()).error,'provider_off')
  assert.equal((await request('/v1/leave',{},token)).status,200)
  assert.equal((await catalog(token)).status,401)
  if(kepler){
    const ddl=readFileSync(path.join(__dirname,'private-probe.sql'),'utf8').split(';').filter(x=>x.trim())
    await db.batch(ddl.map(q=>db.prepare(q)))
    const test=await mf.getWorker('probe')
    await test.scheduled()
    const result=await db.prepare('SELECT * FROM ai_pilot_qa').first()
    assert.equal(result.state,'pass',JSON.stringify(result))
    await test.scheduled()
    assert.deepEqual(await db.prepare('SELECT * FROM ai_pilot_qa').first(),result)
    assert.equal((await db.prepare('SELECT COUNT(*) AS n FROM ai_devices').first()).n,0)
    console.log('PASS internal scheduled acceptance probe, no secrets and no surviving device',result.checks)
  }
  console.log('PASS device-authorized direct Kepler reads only, origin/method guard and revocation')
  assert.equal((await db.prepare('SELECT COUNT(*) AS n FROM ai_runs').first()).n,0)
  console.log('PASS local workerd + D1 + release Wasm: owner guard, pairing, schema, hotel stream, model off, leave')
}
run().finally(()=>mf.dispose()).catch(e=>{console.error(e);process.exitCode=1})
