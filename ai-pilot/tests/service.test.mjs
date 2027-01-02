import {test} from 'node:test'
import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'
import {DatabaseSync} from 'node:sqlite'
import {makeService} from '../service.mjs'
import {searchHotels} from '../hotels.mjs'
import {events} from '../responses.mjs'

// JS I/O tests run before the Wasm build. RUN_WASM=1 exercises the real compiled Rust ABI.
const rust=process.env.RUN_WASM==='1'?await import('../gateway/pkg/kepler_ai_gateway.js'):null
if (rust) rust.initSync({module:readFileSync(new URL('../gateway/pkg/kepler_ai_gateway_bg.wasm',import.meta.url))})
class TransportTestEnvelope {
  seq=0
  constructor(runId){this.runId=runId}
  push(raw){return JSON.stringify({v:1,runId:this.runId,seq:++this.seq,...JSON.parse(raw)})}
  free(){}
}
const OWNER_ORIGIN='https://admin.example.test', PILOT_ORIGIN='https://ai.example.test'
const model='test-pilot', secret='test-only-fake-token'
const sse=(...list)=>{
  const bytes=new TextEncoder().encode(list.map(x=>'event: message\r\ndata: '+JSON.stringify(x)+'\r\n\r\n').join(''))
  return new Response(new ReadableStream({start(c){
    for (let i=0;i<bytes.length;i+=3) c.enqueue(bytes.slice(i,i+3))
    c.close()
  }}),{headers:{'content-type':'text/event-stream'}})
}
const delta=delta=>({type:'response.output_text.delta',delta})
const done=(...output)=>({type:'response.completed',response:{model,status:'completed',output}})
const answer=text=>done({type:'message',role:'assistant',status:'completed',
  phase:'final_answer',content:[{type:'output_text',text}]})
const call=(args={city:'Makkah',query:null},name='search_hotels')=>({type:'function_call',namespace:'iumrah',call_id:'fixture_1',name,arguments:JSON.stringify(args)})
function fixture(){
  const db=new DatabaseSync(':memory:')
  db.exec('PRAGMA foreign_keys=ON;'+readFileSync(new URL('../schema.sql',import.meta.url),'utf8'))
  const AI_DB={
    prepare(query){
      const p=db.prepare(query)
      return {args:[],bind(...args){this.args=args;return this},
        first(){return p.get(...this.args)},run(){return p.run(...this.args)}}
    },
    batch(statements){return statements.map(s=>s.run())}
  }
  const env={AI_DB,OWNER_ORIGIN,PILOT_ORIGIN, KEPLER_HOST:'sandbox.test', KEPLER:{fetch:async req=>{
    assert.equal(req.url,'https://sandbox.test/api/catalog/hotels?city=Makkah')
    assert.equal(req.headers.get('authorization'),null)
    return Response.json({hotels:[{status:'published',id:'HT_1',city:'Makkah',name:'Example',secret:'never',stars:4}]},
      {headers:{'x-iumrah-api':'ios-rust-2.1'}})
  }}}
  const deps={owner:{isOwner:async r=>r.headers.get('x-test')==='owner',
      getActiveProvider:async()=>({model,accessToken:secret,revision:4}),isRevisionActive:async(_,r)=>r===4,
      handleOwner:()=>new Response(null,{status:404})},
    searchHotels,validate:rust?.validate_turn??(s=>s),Events:rust?.Events??TransportTestEnvelope,
    inference:async()=>sse(delta('مرحبا'),delta(' · Мекка'),answer('مرحبا · Мекка'))}
  const service=makeService(deps)
  const jobs=[]
  const post=(path,data={},token,opts={})=>{
    const admin=path.startsWith('/owner')
    const headers={'Content-Type':'application/json',...(admin?{Origin:OWNER_ORIGIN,'x-test':'owner'}:{}),
      ...(token?{Authorization:'Bearer '+token}:{}),...opts.headers}
    return service(new Request((opts.origin??(admin?OWNER_ORIGIN:PILOT_ORIGIN))+path,
      {method:'POST',body:JSON.stringify(data),headers,signal:opts.signal}),env,{waitUntil:p=>jobs.push(p)})
  }
  const issue=async()=> (await (await post('/owner/pair')).json()).code
  const auth=async()=> (await (await post('/v1/pair',{code:await issue()})).json()).token
  const turn=(runId=crypto.randomUUID())=>({v:1,runId,mode:'chat',locale:'ru',messages:[{role:'user',text:'Найди отель'}]})
  const collect=async res=>{
    assert.equal(res.status,200)
    const lines=(await res.text()).trim().split('\n').map(JSON.parse)
    await Promise.all(jobs)
    lines.forEach((x,i)=>{ assert.equal(x.seq,i+1);assert.equal(x.v,1);assert.equal(x.runId,lines[0].runId) })
    return lines
  }
  const receipt=(headers={},suffix='',origin=OWNER_ORIGIN)=>service(
    new Request(origin+'/owner/receipt'+suffix,{headers:{'x-test':'owner',...headers}}),env,{waitUntil:p=>jobs.push(p)})
  return {db,deps,env,post,issue,auth,turn,collect,jobs,receipt}
}

test('deny cross-host owner actions, browser side effects and unknown devices',async()=>{
  const {post,turn}=fixture()
  for(const headers of [{'x-test':''},{Origin:PILOT_ORIGIN},{'Sec-Fetch-Site':'cross-site'}])
    assert.equal((await post('/owner/pair',{},null,{headers})).status,403)
  assert.equal((await post('/owner/pair',{},null,{origin:PILOT_ORIGIN})).status,404)
  assert.equal((await post('/v1/turn',turn())).status,401)
  assert.equal((await post('/v1/pair',{},null,{headers:{Origin:OWNER_ORIGIN}})).status,404)
})
test('expiry, replacement, single-use grant, hashed storage, revoke all',async()=>{
  const {post,db,issue,turn}=fixture()
  const old=await issue(), code=await issue()
  assert.match(code,/^([A-Z2-9]{4}-){2}[A-Z2-9]{4}$/)
  assert.equal((await post('/v1/pair',{code:old})).status,401)
  const pair=await Promise.all([post('/v1/pair',{code}),post('/v1/pair',{code})])
  assert.deepEqual(pair.map(r=>r.status).sort(),[200,401])
  const {token,expiresAt}=await pair.find(r=>r.ok).json()
  assert.ok(expiresAt>Date.now()/1000+14395)
  assert.ok(!JSON.stringify(db.prepare('SELECT * FROM ai_devices').all()).includes(token))
  const other=await issue()
  db.exec('UPDATE ai_devices SET expires=1 WHERE code_hash IS NOT NULL')
  assert.equal((await post('/v1/pair',{code:other})).status,401)
  await post('/owner/unpair')
  assert.equal((await post('/v1/turn',turn(),token)).status,401)
})
test('SSE byte cuts, proper terminal, bounded trace, no repeat or raw text in database',async()=>{
  const {post,turn,auth,collect,db}=fixture(), t=turn(), token=await auth()
  const lines=await collect(await post('/v1/turn',t,token))
  assert.equal(lines[0].type,'start')
  assert.equal(lines.at(-1).type,'done')
  assert.equal(lines.map(e=>e.text).join(''),'مرحبا · Мекка')
  const trace=db.prepare('SELECT * FROM ai_runs').get()
  assert.equal(trace.revision,4)
  assert.equal(trace.state,'complete')
  assert.doesNotMatch(JSON.stringify(trace),/Найди|مرحبا|Мекка|token/)
  assert.equal((await post('/v1/turn',t,token)).status,429)
})
test('one read-only tool, native trusted results, grounded second request and no auth propagation',async()=>{
  const {post,turn,auth,collect,deps}=fixture()
  const calls=[]
  deps.inference=async (url,init)=>{
    assert.equal(init.headers.Authorization,'Bearer '+secret)
    assert.equal(url,'https://api.openai.com/v1/responses')
    const body=JSON.parse(init.body)
    assert.equal(body.store,false)
    assert.equal(body.model,model)
    calls.push(body)
    return calls.length===1?sse(done(call())):sse(delta('Example'),answer('Example'))
  }
  const lines=await collect(await post('/v1/turn',turn(),await auth()))
  assert.deepEqual(lines.map(e=>e.type),['start','search','hotels','delta','done'])
  assert.equal(lines[2].hotels[0].id,'HT_1')
  assert.equal(calls[0].tools[0].tools[0].name,'search_hotels')
  assert.ok(!calls[1].tools)
  assert.match(JSON.stringify(calls[1].input),/Example/)
  assert.doesNotMatch(JSON.stringify({calls,lines}),/never|HT_2|test-only-fake-token/)
})
test('model disabled, direct catalogue survives, no inference call',async()=>{
  const {post,turn,auth,collect,deps}=fixture(),token=await auth()
  deps.owner.getActiveProvider=async()=>null
  deps.inference=()=>assert.fail()
  assert.deepEqual(await (await post('/v1/turn',turn(),token)).json(),{error:'provider_off'})
  const lines=await collect(await post('/v1/turn',{v:1,runId:crypto.randomUUID(),locale:'uz',mode:'hotels',city:'Makkah'},token))
  assert.deepEqual(lines.map(e=>e.type),['start','search','hotels','done'])
})
test('invalid tool, wrong city, mixed text, duplicate tool, incomplete SSE and quota fail closed',async()=>{
  for (const response of [sse(done(call({},'book'))),sse(done(call({city:'x',query:null}))),sse(delta('unsafe'),done(call())),
    sse(done(call(),call())),sse(delta('partial')),sse({type:'response.failed'}),new Response(null,{status:429})]) {
    const {post,turn,auth,collect,deps}=fixture()
    deps.inference=async()=>response
    const lines=await collect(await post('/v1/turn',turn(),await auth()))
    assert.equal(lines.at(-1).type,'error')
    assert.ok(!lines.some(e=>e.type==='done'||e.type==='hotels'))
  }
})
test('revoke provider during a tool step prevents followup and card disclosure',async()=>{
  const {post,turn,auth,collect,deps}=fixture()
  deps.inference=async()=>sse(done(call()))
  deps.searchHotels=async()=>{deps.owner.isRevisionActive=async()=>false;return []}
  const lines=await collect(await post('/v1/turn',turn(),await auth()))
  assert.equal(lines.at(-1).code,'provider_off')
  assert.ok(!lines.some(e=>e.type==='hotels'))
})
test('cancellation scoped to this device, upstream aborted and concurrent run blocked',async()=>{
  const {post,turn,auth,jobs,deps,db}=fixture(),a=await auth(),b=await auth(),t=turn()
  let started,aborted=false
  const ready=new Promise(resolve=>{started=resolve})
  deps.inference=async(_,init)=>new Promise((_,reject)=>{
    init.signal.addEventListener('abort',()=>{aborted=true;reject(init.signal.reason)})
    started()
  })
  const response=await post('/v1/turn',t,a)
  await ready
  await post('/v1/cancel',{runId:t.runId},b)
  assert.equal(db.prepare('SELECT state FROM ai_runs').get().state,'running')
  assert.equal((await post('/v1/turn',turn(),a)).status,429)
  await post('/v1/cancel',{runId:t.runId},a)
  await response.body.cancel()
  await Promise.all(jobs)
  assert.ok(aborted)
  assert.equal(db.prepare('SELECT state FROM ai_runs').get().state,'cancelled')
})
test('leave deletes activity with session, malformed inputs are bounded',async()=>{
  const {post,turn,auth,collect,db}=fixture(),token=await auth()
  assert.equal((await post('/v1/turn',{blob:'a'.repeat(35000)},token)).status,400)
  await collect(await post('/v1/turn',turn(),token))
  await post('/v1/leave',{},token)
  assert.equal(db.prepare('SELECT COUNT(*) n FROM ai_runs').get().n,0)
  assert.equal((await post('/v1/turn',turn(),token)).status,401)
})
test('SSE parser rejects invalid event JSON and handles comments',async()=>{
  const data=new Response(': keep alive\n\ndata: {\n'+'data: "a":1}\n\ndata: [DONE]\n\n')
  assert.deepEqual(await Array.fromAsync(events(data.body)),[{a:1}])
  await assert.rejects(Array.fromAsync(events(new Response('data: {]\n\n').body)))
})

test('mobile capability explicitly reflects pause without disclosing model or grant',async()=>{
  const {post,auth,deps}=fixture(),token=await auth()
  assert.deepEqual(await (await post('/v1/session',{},token)).json(),{modelReady:true})
  deps.owner.getActiveProvider=async()=>null
  assert.deepEqual(await (await post('/v1/session',{},token)).json(),{modelReady:false})
  await post('/owner/unpair')
  assert.equal((await post('/v1/session',{},token)).status,401)
})
test('immediate next request after terminal sequence is not counted as concurrent',async()=>{
  const {post,turn,auth}=fixture(),token=await auth()
  for (let i=0;i<8;i++){
    const result=await post('/v1/turn',turn(),token)
    assert.equal(result.status,200)
    assert.match(await result.text(),/"done"/)
  }
  assert.equal((await post('/v1/turn',turn(),token)).status,429)
})

async function served(f,token,options={}) {
  const t=f.turn()
  f.deps.inference=async(_url,init)=>JSON.parse(init.body).tools?sse(done(call())):
    options.fail?sse(delta('Partial only'),{type:'response.failed'}):sse(delta('Completed hotel summary'),answer('Completed hotel summary'))
  const lines=await f.collect(await f.post('/v1/turn',t,token))
  assert.equal(lines.at(-1).type,options.fail?'error':'done')
  return t.runId
}

test('owner receipt is GET-only, same-site and unavailable to the paired device',async()=>{
  const f=fixture(),token=await f.auth()
  await served(f,token)
  for(const [headers,suffix] of [[{'x-test':'not-owner'}],[{Origin:PILOT_ORIGIN}],
    [{'Sec-Fetch-Site':'cross-site'}],[{},'?run=unknown']]) {
    assert.equal((await f.receipt(headers,suffix)).status,403)
  }
  assert.equal((await f.post('/owner/receipt')).status,403)
  assert.equal((await f.receipt({Authorization:'Bearer '+token},'',PILOT_ORIGIN)).status,404)
  const response=await f.receipt({'Sec-Fetch-Site':'same-origin'})
  assert.equal(response.status,200)
  assert.match(response.headers.get('cache-control'),/no-store/)
})

test('only a complete current chat with nonempty trusted cards and visible text can produce a receipt',async()=>{
  const f=fixture(), token=await f.auth()
  const value=async()=> (await (await f.receipt()).json()).receipt
  await f.collect(await f.post('/v1/turn',f.turn(),token))
  await f.collect(await f.post('/v1/turn',{v:1,mode:'hotels',runId:crypto.randomUUID(),locale:'ru',city:'Makkah'},token))
  await served(f,token,{fail:true})
  f.deps.searchHotels=async()=>[]
  await served(f,token)
  assert.equal(await value(),null)
  f.deps.searchHotels=searchHotels
  const id=await served(f,token)
  const receipt=await value()
  assert.deepEqual(Object.keys(receipt).sort(),['cards','completedAt','elapsedMs','firstTextMs','model','revision','runSuffix'])
  assert.equal(receipt.model,model)
  assert.equal(receipt.revision,4)
  assert.equal(receipt.cards,1)
  assert.equal(receipt.runSuffix,id.slice(-8))
  assert.ok(receipt.completedAt>0 && Number.isInteger(receipt.completedAt))
  assert.ok(receipt.firstTextMs>=0 && receipt.elapsedMs>=receipt.firstTextMs)
  const rows=f.db.prepare('SELECT * FROM ai_receipts').all()
  assert.equal(rows.length,1)
  assert.doesNotMatch(JSON.stringify(rows),/Example|отель|Найди|HT_1|Completed|summary|token|never|owner-secret/)
  assert.equal(JSON.stringify(receipt).includes(id),false)
  await served(f,token,{fail:true})
  assert.deepEqual(await value(),receipt)
  const latest=await served(f,token)
  assert.equal((await value()).runSuffix,latest.slice(-8))
  f.deps.owner.getActiveProvider=async()=>({model:'different',revision:4})
  assert.equal(await value(),null)
  f.deps.owner.getActiveProvider=async()=>({model,revision:5})
  assert.equal(await value(),null)
  f.deps.owner.getActiveProvider=async()=>({model,revision:4})
  f.deps.owner.isRevisionActive=async()=>false
  assert.equal(await value(),null)
  f.deps.owner.getActiveProvider=async()=>null
  assert.equal(await value(),null)
})

test('receipts are tied to an active device, expire with it and cascade on leave or owner unpair',async()=>{
  const f=fixture(), a=await f.auth(), b=await f.auth()
  const value=async()=> (await (await f.receipt()).json()).receipt
  const earlier=await served(f,a)
  const latest=await served(f,b)
  assert.equal((await value()).runSuffix,latest.slice(-8))
  await f.post('/v1/leave',{},b)
  assert.equal((await value()).runSuffix,earlier.slice(-8))
  f.db.exec('UPDATE ai_devices SET expires=1')
  assert.equal(await value(),null)
  await f.post('/owner/unpair')
  assert.equal(f.db.prepare('SELECT count(*) AS n FROM ai_receipts').get().n,0)
})

test('previous schema without receipts can continue, repeated migration keeps current sessions',async()=>{
  const f=fixture(), token=await f.auth()
  f.db.exec('DROP TABLE ai_receipts')
  await served(f,token)
  assert.deepEqual(await (await f.receipt()).json(),{receipt:null})
  const sql=readFileSync(new URL('../schema.sql',import.meta.url),'utf8')
  f.db.exec(sql)
  const valid=await served(f,token)
  f.db.exec(sql)
  assert.equal((await (await f.receipt()).json()).receipt.runSuffix,valid.slice(-8))
})

test('08 · chat, voice and follow-up calls share one daily ceiling across leave, re-pair and migration',async()=>{
  const f=fixture()
  f.env.PILOT_DAILY_MODEL_CALLS='3'
  f.env.PILOT_VOICE_MODE='device-text-v1'
  const a=await f.auth(),b=await f.auth()
  const invoked=[]
  f.deps.inference=async(_url,init)=>{
    invoked.push(JSON.parse(init.body))
    return invoked.length===1?sse(done(call())):sse(delta('Result'),answer('Result'))
  }
  const ask=async(token,voice=false)=>f.collect(await f.post(voice?'/v1/voice/turn':'/v1/turn',f.turn(),token,
    voice?{headers:{'X-Iumrah-Voice-Revision':'4'}}:{}))
  assert.equal((await ask(a)).at(-1).type,'done')
  assert.equal(invoked.length,2)
  const results=await Promise.all([ask(a),ask(b,true)])
  assert.deepEqual(results.map(l=>l.at(-1).code??l.at(-1).type).sort(),['done','limit'])
  assert.equal(invoked.length,3)
  await f.post('/v1/leave',{},a)
  await f.post('/owner/unpair')
  f.db.exec(readFileSync(new URL('../schema.sql',import.meta.url),'utf8'))
  const c=await f.auth()
  assert.equal((await ask(c)).at(-1).code,'limit')
  assert.equal(invoked.length,3)
  const usage=f.db.prepare('SELECT * FROM ai_generation_budget').get()
  assert.equal(usage.used,3)
  assert.deepEqual(Object.keys(usage).sort(),['blocked_until','day_utc','id','used'])
  f.db.exec('UPDATE ai_generation_budget SET day_utc=day_utc-1')
  assert.equal((await ask(c)).at(-1).type,'done')
  assert.equal(f.db.prepare('SELECT used FROM ai_generation_budget').get().used,1)
  f.db.exec('UPDATE ai_generation_budget SET day_utc=day_utc+1')
  assert.equal((await ask(c)).at(-1).code,'limit')
  assert.equal(invoked.length,4)
})

test('08 · turn with a tool cannot overrun the final slot or retry the provider',async()=>{
  const f=fixture(),a=await f.auth()
  f.env.PILOT_DAILY_MODEL_CALLS='1'
  let calls=0
  f.deps.inference=async()=>{calls++;return sse(done(call()))}
  const lines=await f.collect(await f.post('/v1/turn',f.turn(),a))
  assert.equal(lines.at(-1).code,'limit')
  assert.ok(!lines.some(x=>x.type==='done'))
  assert.equal(calls,1)
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM ai_receipts').get().n,0)
})

test('08 · exhausted, malformed and missing budgets stop inference while direct search survives',async()=>{
  for (const value of ['0','-1','160.0',' 2','161','',null]) {
    const f=fixture(),a=await f.auth()
    if (value===null) f.db.exec('DROP TABLE ai_generation_budget')
    else f.env.PILOT_DAILY_MODEL_CALLS=value
    let calls=0
    f.deps.inference=async()=>{calls++;return sse(delta('never'),answer('never'))}
    const blocked=await f.collect(await f.post('/v1/turn',f.turn(),a))
    assert.equal(blocked.at(-1).code,value==='0'?'limit':'unavailable')
    assert.equal(calls,0)
    const direct=await f.collect(await f.post('/v1/turn',{v:1,runId:crypto.randomUUID(),locale:'en',mode:'hotels',city:'Makkah'},a))
    assert.equal(direct.at(-1).type,'done')
    assert.equal(calls,0)
  }
})

test('08 · provider 429 suspends generation across devices, without retry or leakage',async()=>{
  const f=fixture(),a=await f.auth(),b=await f.auth()
  let calls=0
  f.deps.inference=async()=>{calls++;return new Response('private upstream details',{status:429,headers:{'retry-after':'600'}})}
  for(const token of [a,b]) {
    const lines=await f.collect(await f.post('/v1/turn',f.turn(),token))
    assert.equal(lines.at(-1).code,'limit')
    assert.doesNotMatch(JSON.stringify(lines),/private upstream|600/)
  }
  assert.equal(calls,1)
  const stats=f.db.prepare('SELECT used,blocked_until-unixepoch() AS wait FROM ai_generation_budget').get()
  assert.equal(stats.used,1)
  assert.ok(stats.wait>=590 && stats.wait<=600)
  f.db.exec('UPDATE ai_generation_budget SET blocked_until=0')
  f.deps.inference=async()=>sse(delta('Ready'),answer('Ready'))
  assert.equal((await f.collect(await f.post('/v1/turn',f.turn(),b))).at(-1).type,'done')
})

test('08 · Stop releases the slot before provider headers arrive, drops late bytes and never refunds an ambiguous call',
  {timeout:4000},async()=>{
  const f=fixture(),a=await f.auth()
  let started,send,cancelled=false
  const ready=new Promise(r=>{started=r})
  const waiting=new Promise(r=>{send=r})
  f.deps.inference=async()=>{started();return waiting}
  const response=await f.post('/v1/turn',f.turn(),a)
  await ready
  await response.body.cancel()
  await Promise.all(f.jobs)
  assert.equal(f.db.prepare('SELECT state FROM ai_runs').get().state,'cancelled')
  assert.equal(f.db.prepare('SELECT used FROM ai_generation_budget').get().used,1)
  f.deps.inference=async()=>sse(delta('New'),answer('New'))
  assert.equal((await f.collect(await f.post('/v1/turn',f.turn(),a))).at(-1).type,'done')
  send(new Response(new ReadableStream({cancel(){cancelled=true}})))
  await new Promise(r=>setImmediate(r))
  assert.equal(cancelled,true)
  assert.equal(f.db.prepare('SELECT used FROM ai_generation_budget').get().used,2)
})

test('08 · revoke during quota reservation suppresses dispatch and stops the run',async()=>{
  const f=fixture(),a=await f.auth()
  let calls=0
  f.deps.inference=async()=>{calls++;return sse(delta('never'),answer('never'))}
  f.deps.owner.isRevisionActive=async()=>!f.db.prepare('SELECT 1 FROM ai_generation_budget').get()
  const result=await f.collect(await f.post('/v1/turn',f.turn(),a))
  assert.equal(result.at(-1).code,'provider_off')
  assert.equal(calls,0)
})

test('08 · guest itinerary requires a live pairing even if unpair races the response body',async()=>{
  const f=fixture(),a=await f.auth()
  let calls=0
  const read=path=>makeService(f.deps)(new Request('https://sandbox.test'+path,{headers:{
    'x-iumrah-client':'ios-rust-2.1','x-iumrah-pilot':'Bearer '+a,'x-booking-token':'x'.repeat(43)}}),f.env,{})
  let signalBody,send
  const waiting=new Promise(r=>{signalBody=r})
  f.env.KEPLER.fetch=async req=>{
    calls++
    assert.equal(req.headers.get('x-iumrah-pilot'),null)
    assert.equal(req.headers.get('x-booking-token'),'x'.repeat(43))
    return new Response(new ReadableStream({start(c){send=c},pull(){signalBody()}}),
      {headers:{'x-iumrah-api':'ios-rust-2.1','content-type':'application/json'}})
  }
  assert.equal((await read('/api/catalog/hotels?city=Makkah')).status,403)
  const pending=read('/api/catalog/hotels/client/trips/IUM-1234-ABCDEFG/itinerary')
  await waiting
  await f.post('/owner/unpair')
  send.enqueue(new TextEncoder().encode('{"secret":"guest itinerary"}'))
  send.close()
  const result=await pending
  assert.equal(calls,1)
  assert.equal(result.status,401)
  assert.deepEqual(await result.json(),{error:'unpaired'})
})

test('session and device speech are not offered on a spent, paused or missing allowance', async()=>{
  for(const reason of ['empty','spent','429','migration']) {
    const f=fixture(), grant=await f.auth()
    f.env.PILOT_VOICE_MODE='device-text-v1'
    if(reason==='empty') f.env.PILOT_DAILY_MODEL_CALLS='0'
    if(reason==='spent') {
      f.env.PILOT_DAILY_MODEL_CALLS='1'
      await f.collect(await f.post('/v1/turn',f.turn(),grant))
    }
    if(reason==='429') {
      f.deps.inference=async()=>new Response(null,{status:429})
      await f.collect(await f.post('/v1/turn',f.turn(),grant))
    }
    if(reason==='migration') f.db.exec('DROP TABLE ai_generation_budget')
    const before=f.db.prepare('SELECT count(*) AS n FROM ai_runs').get().n
    assert.deepEqual(await (await f.post('/v1/session',{},grant)).json(),{modelReady:false},reason)
    const voice=await (await f.post('/v1/voice/session',{v:1},grant)).json()
    assert.equal(voice.transport,'off',reason)
    assert.equal(voice.revision,null,reason)
    assert.equal(f.db.prepare('SELECT count(*) AS n FROM ai_runs').get().n,before,reason)
    const manual={v:1,mode:'hotels',runId:crypto.randomUUID(),locale:'ru',city:'Makkah'}
    assert.equal((await f.collect(await f.post('/v1/turn',manual,grant))).at(-1).type,'done')
  }
})

test('a session revoked while checking model access cannot authorize speech or advertise chat', async()=>{
  for(const [path,data] of [['/v1/session',{}],['/v1/voice/session',{v:1}]]) {
    const f=fixture(), grant=await f.auth()
    f.env.PILOT_VOICE_MODE='device-text-v1'
    f.deps.owner.getActiveProvider=async()=>{
      await f.post('/owner/unpair')
      return {model,revision:4,accessToken:secret}
    }
    assert.equal((await f.post(path,data,grant)).status,401)
  }
})

test('pairing codes and contact details stop before model dispatch or run creation, including speech and history',async()=>{
  const f=fixture(), grant=await f.auth()
  f.env.PILOT_VOICE_MODE='device-text-v1'
  let calls=0
  f.deps.inference=()=>{calls++;throw Error('unexpected dispatch')}
  for(const text of [await f.issue(), 'test.person@example.test', '+998 90 123 45 67',grant]) {
    const turn={...f.turn(),messages:[{role:'user',text}]}
    for(const [path,opts] of [['/v1/turn',{}],['/v1/voice/turn',{headers:{'X-Iumrah-Voice-Revision':'4'}}]]) {
      const response=await f.post(path,turn,grant,opts)
      assert.equal(response.status,400)
      assert.deepEqual(await response.json(),{error:'private_input'})
    }
    const history={...f.turn(),messages:[...turn.messages,{role:'assistant',text:'ok'},{role:'user',text:'next'}]}
    assert.equal((await f.post('/v1/turn',history,grant)).status,400)
  }
  assert.equal(calls,0)
  assert.equal(f.db.prepare('SELECT count(*) AS n FROM ai_runs').get().n,0)
})

test('a denied generation pauses only the failing owner revision and prevents a blind retry', async()=>{
  for (const status of [401,403,404]) {
    const f=fixture(), grant=await f.auth()
    let calls=0,active=true
    const get=f.deps.owner.getActiveProvider
    f.deps.owner.getActiveProvider=()=>active?get():null
    f.deps.owner.pauseDeniedRevision=async(_env,revision)=>{
      assert.equal(revision,4)
      active=false
    }
    f.deps.inference=async()=>{calls++;return new Response('private detail',{status})}
    const frames=await f.collect(await f.post('/v1/turn',f.turn(),grant))
    assert.equal(frames.at(-1).code,'provider_off')
    assert.doesNotMatch(JSON.stringify(frames),/private detail/)
    assert.deepEqual(await (await f.post('/v1/session',{},grant)).json(),{modelReady:false})
    assert.equal((await f.post('/v1/turn',f.turn(),grant)).status,503)
    assert.equal(calls,1)
  }
})

test('chat and speech readiness honor this device’s rolling and session caps without spending allowance',async()=>{
  const f=fixture(), a=await f.auth(), b=await f.auth()
  f.env.PILOT_VOICE_MODE='device-text-v1'
  const check=async(token,ready)=>{
    assert.equal((await (await f.post('/v1/session',{},token)).json()).modelReady,ready)
    const permit=await (await f.post('/v1/voice/session',{v:1},token)).json()
    assert.equal(permit.transport,ready?'device-text-v1':'off')
  }
  const device=f.db.prepare('SELECT id FROM ai_devices ORDER BY rowid LIMIT 1').get().id
  const add=f.db.prepare("INSERT INTO ai_runs(id,device,mode,state,started) VALUES(?,?,'hotels','complete',unixepoch())")
  for(let i=0;i<8;i++) add.run(crypto.randomUUID(),device)
  await check(a,false); await check(b,true)
  f.db.exec('UPDATE ai_runs SET started=unixepoch()-61')
  await check(a,true)
  for(let i=8;i<80;i++) add.run(crypto.randomUUID(),device)
  f.db.exec('UPDATE ai_runs SET started=unixepoch()-61')
  await check(a,false); await check(b,true)
  assert.equal(f.db.prepare('SELECT count(*) AS n FROM ai_generation_budget').get().n,0)
})
