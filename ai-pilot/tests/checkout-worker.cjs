// End-to-end against both compiled Workers, isolated in-memory D1 and no outbound services.
'use strict'
process.env.CLOUDFLARE_CF_FETCH_ENABLED='false'
process.env.NODE_ENV='test'
const {Miniflare}=require('miniflare')
const {readFileSync,readdirSync,writeFileSync}=require('node:fs')
const {DatabaseSync}=require('node:sqlite')
const {createHash,randomUUID,randomBytes}=require('node:crypto')
const path=require('node:path')
const assert=require('node:assert/strict')
const {seedSQL,query}=require('./travel-seed.cjs')
const local=require('./kepler-local.cjs')
const root=path.resolve(__dirname,'..')
const gateway=path.resolve(process.argv[2]),kepler=path.resolve(process.argv[3])
const cfg=JSON.parse(readFileSync(path.join(root,'wrangler.example.jsonc')))
const wasm=readdirSync(gateway).filter(n=>n.endsWith('.wasm'))
const raw=f=>readFileSync(f,'utf8')
let external=0
function deny(){external++;return new Response(null,{status:403})}
const app={name:'gateway',compatibilityDate:cfg.compatibility_date,compatibilityFlags:cfg.compatibility_flags,
  bindings:{...cfg.vars,PILOT_BOOKING_MODE:'sandbox-v1'},d1Databases:['AI_DB'],modulesRoot:gateway,
  modules:[{path:path.join(gateway,'index.js'),type:'ESModule'},
    ...wasm.map(n=>({path:path.join(gateway,n),type:'CompiledWasm'}))],
  outboundService:deny,serviceBindings:{KEPLER:'kepler'}}
const privateWorker=local.worker(kepler)
privateWorker.bindings={PILOT_QUOTE_SEAL_KEY:randomBytes(32).toString('base64url')}
privateWorker.outboundService=deny
const mf=new Miniflare({workers:[app,privateWorker]})

async function schema(db,file){
  const tmp=new DatabaseSync(':memory:')
  tmp.exec(raw(file))
  const statements=tmp.prepare("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' AND type IN ('table','index') ORDER BY type DESC").all()
  for(let i=0;i<statements.length;i+=18) await db.batch(statements.slice(i,i+18).map(r=>db.prepare(r.sql)))
  tmp.close()
}
async function run(){
  const ai=await mf.getD1Database('AI_DB','gateway')
  await schema(ai,path.join(root,'schema.sql'))
  await schema(ai,path.join(root,'owner/schema.sql'))
  const hotels=await mf.getD1Database('PILOT_HOTELS_DB','kepler')
  const bookings=await mf.getD1Database('PILOT_BOOKINGS_DB','kepler')
  await schema(hotels,path.join(kepler,'empty-HOTELS.sql'))
  await schema(bookings,path.join(kepler,'empty-BOOKINGS.sql'))
  if(!(await hotels.prepare("SELECT name FROM sqlite_master WHERE name='pilot_checkout'").first()))
    await schema(hotels,path.join(root,'kepler/pilot-checkout.sql'))
  const clock=Date.now()
  await hotels.batch(seedSQL(clock).map(stmt=>hotels.prepare(stmt)))
  const post=(name,body,auth)=>mf.dispatchFetch(cfg.vars.PILOT_ORIGIN+'/v1/'+name,{
    method:'POST',headers:{'content-type':'application/json',...(auth?{authorization:'Bearer '+auth}:{})},
    body:JSON.stringify(body)})
  const pair=async code=>{
    await ai.prepare('INSERT INTO ai_devices(id,code_hash,expires) VALUES(?,?,unixepoch()+300)')
      .bind(randomUUID(),createHash('sha256').update(code).digest('base64url')).run()
    const paired=await post('pair',{code})
    assert.equal(paired.status,200)
    return (await paired.json()).token
  }
  const user=await pair('ABCDEFGHJKLM'),other=await pair('NAPQRSTUVWXY')
  const request=async(name,body,expected=200,auth=user)=>{
    const res=await post('booking/'+name,body,auth)
    const value=await res.json()
    assert.equal(res.status,expected,name+' '+res.status+' '+String(value.error))
    assert(!JSON.stringify(value).match(/accessToken|verificationToken|notificationIntent|quoteProof|supplierCost|markupUsd|PILOT_QUOTE_SEAL_KEY|private_id|token_hash/i))
    return value
  }
  const select=async(prior=null,train=true)=>{
    const manual={v:1,runId:randomUUID(),locale:'ru',mode:'chat',messages:[{role:'user',text:'Подобрать поездку'}],
      travel:{v:1,render:1,query:{...query(clock),train},...(prior?{context:prior}:{})}}
    const response=await post('turn',manual,user)
    const events=(await response.text()).trim().split('\n').map(JSON.parse)
    assert.deepEqual(events.map(e=>e.type),['start','search','travel','delta','done'])
    const trip=events[2].travel
    const choice={v:1,requestId:randomUUID(),offerId:trip.offers[0].id,revision:trip.revision,
      draftId:trip.rich.draftId,context:trip.context}
    const selected=await post('travel/select',choice,user)
    assert.equal(selected.status,200)
    const receipt=await selected.json()
    return {body:{...choice,receiptId:receipt.receiptId,locale:'ru'},trip,receipt}
  }
  const count=async(db,table)=>(await db.prepare('SELECT count(*) AS n FROM '+table).first()).n
  const record=(name,v)=>{
    if(process.env.BOOKING_CAPTURE) writeFileSync(path.join(process.env.BOOKING_CAPTURE,name+'.json'),JSON.stringify(v)+'\n',{flag:'wx',mode:0o600})
  }
  const s=await select(), b=s.body
  await request('prepare',b,401,null)
  await request('prepare',b,409,other)
  await request('prepare',{...b,receiptId:randomUUID()},409)
  await request('prepare',{...b,totalCents:1},400)
  await request('prepare',{...b,contact:'override'},400)
  await request('commit',{...b,quoteId:randomUUID(),confirmed:true},409)
  assert.equal(await count(bookings,'bookings'),0)
  await request('status',{v:1,requestId:b.requestId},404)
  const ready=await request('prepare',b)
  assert.equal(ready.state,'ready')
  assert.equal(ready.sandbox,true)
  assert.equal(ready.totalCents,489000)
  assert.equal(ready.perPersonCents,163000)
  assert.equal(ready.currency,'USD')
  assert(ready.expiresAt<=Math.floor(Date.now()/1000)+300)
  assert.deepEqual(await request('prepare',b),ready)
  assert.deepEqual(await request('prepare',{...b,locale:'uz-cyrl'}),ready)
  const commit={...b,quoteId:ready.quoteId,confirmed:true}
  await request('commit',{...commit,confirmed:false},400)
  await request('commit',{...commit,quoteId:randomUUID()},409)
  await request('commit',{...commit,revision:2},409)
  await request('commit',commit,409,other)
  assert.equal(await count(bookings,'bookings'),0)
  console.log('PASS verified D1 selection, same quote on retry, no insertion before explicit consent, wrong device and amount denied')
  const cancelled={v:1,requestId:b.requestId,quoteId:ready.quoteId}
  assert.equal((await request('cancel',cancelled)).state,'cancelled')
  assert.equal((await request('cancel',cancelled)).state,'cancelled')
  await request('commit',commit,409)
  const second=await select()
  const prior=await request('prepare',second.body)
  const third=await select(second.body.context,false)
  assert.equal(third.body.revision,2)
  await request('commit',{...second.body,quoteId:prior.quoteId,confirmed:true},409)
  const cheaper=await request('prepare',third.body)
  assert.equal(cheaper.totalCents,444000)
  const cost=delta=>hotels.prepare("UPDATE hotel_price_cache SET nightly_price_usd=nightly_price_usd+? WHERE hotel_id='pilot-wadi'").bind(delta).run()
  await cost(27)
  await request('commit',{...third.body,quoteId:cheaper.quoteId,confirmed:true},409)
  await cost(-27)
  assert.equal(await count(bookings,'bookings'),0)
  const expiring=await select()
  const quote=await request('prepare',expiring.body)
  await ai.prepare('UPDATE ai_booking_operations SET expires=unixepoch()-1 WHERE quote_id=?').bind(quote.quoteId).run()
  await request('commit',{...expiring.body,quoteId:quote.quoteId,confirmed:true},410)
  assert.equal(await count(bookings,'bookings'),0)
  console.log('PASS explicit cancel, stale revision, removing train -450 USD, changed rate, expired checkout all preserve zero bookings')
  const final=await select()
  const prepared=await request('prepare',final.body)
  const action={...final.body,quoteId:prepared.quoteId,confirmed:true}
  record('selection',final);record('prepared',prepared)
  const race=await Promise.all([post('booking/commit',action,user),post('booking/commit',action,user)])
  const statuses=race.map(r=>r.status)
  const replies=await Promise.all(race.map(r=>r.json()))
  assert(statuses.includes(200),JSON.stringify(statuses)+' '+replies.map(r=>r.error).join(','))
  const booked=replies[statuses.indexOf(200)]
  for(const [i,r] of replies.entries()) {
    assert(statuses[i]===200 || (statuses[i]===409 && r.error==='pending'))
    if(statuses[i]===200) assert.equal(r.bookingID,booked.bookingID)
  }
  assert.equal(booked.state,'booked')
  assert.equal(booked.trip.bookingID,booked.booking.id)
  assert.equal(booked.booking.id,booked.bookingID)
  assert.equal(booked.booking.totalUsd,4890)
  assert.equal(booked.booking.status,'AVAILABILITY_CHECK')
  assert.equal(booked.trip.status,'availability_check')
  assert.equal((await request('commit',action)).bookingID,booked.bookingID)
  const ref={v:1,requestId:final.body.requestId}
  const status=await request('status',ref)
  assert.equal(status.bookingID,booked.bookingID)
  const byID={v:1,bookingID:booked.bookingID}
  assert.equal((await request('status',byID)).bookingID,booked.bookingID)
  await request('status',ref,404,other)
  await request('status',byID,404,other)
  assert.equal((await request('list',{v:1},200,other)).records.length,0)
  assert.deepEqual((await request('list',{v:1})).records.map(x=>x.bookingID),[booked.bookingID])
  await request('cancel',{...ref,quoteId:prepared.quoteId},409)
  assert.equal(await count(bookings,'bookings'),1)
  assert.equal(await count(bookings,'booking_events'),1)
  assert.equal(await count(hotels,'pilgrim_trips'),1)
  const stages=(await ai.prepare('SELECT stage FROM ai_booking_audit WHERE request_id=? ORDER BY rowid').bind(ref.requestId).all()).results.map(x=>x.stage)
  assert.deepEqual(stages,['preparing','ready','committing','booked'])
  const stored=await bookings.prepare('SELECT id,total_cents,status FROM bookings').first()
  assert.equal(stored.id,status.bookingID)
  assert.equal(stored.total_cents,489000)
  assert.equal((await hotels.prepare('SELECT booking_id FROM pilgrim_trips').first()).booking_id,status.bookingID)
  console.log('PASS sandbox Kepler writes 1 booking + 1 creation event + 1 trip, 4890 USD, concurrent taps, replay, recovery, list, status, audit')
  record('booking',status)
  // Simulate process loss at the two boundaries around the private write.
  await ai.prepare("UPDATE ai_booking_operations SET state='committing',booking_id=NULL,finished=NULL WHERE request_id=?").bind(ref.requestId).run()
  assert.equal((await request('status',ref)).bookingID,status.bookingID)
  assert.equal(await count(bookings,'bookings'),1)
  const pending=await select(), attempt=await request('prepare',pending.body)
  const retry={...pending.body,quoteId:attempt.quoteId,confirmed:true}
  const key={v:1,requestId:pending.body.requestId}
  await ai.prepare("UPDATE ai_booking_operations SET state='committing',confirmed=unixepoch() WHERE request_id=?").bind(key.requestId).run()
  assert.equal((await request('commit',retry,409)).error,'pending')
  assert.equal((await request('status',key)).state,'committing')
  assert.equal(await count(bookings,'bookings'),1)
  await ai.prepare("UPDATE ai_booking_operations SET confirmed=unixepoch()-31 WHERE request_id=?").bind(key.requestId).run()
  const retryView=await request('status',key)
  assert.equal(retryView.contact,attempt.contact)
  assert.equal(retryView.quoteId,attempt.quoteId)
  assert.equal(await count(bookings,'bookings'),1)
  const recovered=await request('commit',{...retry,locale:'en'})
  assert.equal((await request('commit',retry)).bookingID,recovered.bookingID)
  assert.notEqual(status.bookingID,recovered.bookingID)
  assert.equal(await count(bookings,'bookings'),2)
  assert.equal(await count(hotels,'pilgrim_trips'),2)
  console.log('PASS lost write acknowledgement restored, interrupted second draft requires explicit retry after lease, locale switch preserves quote')
  await post('leave',{},user)
  await request('status',ref,401)
  assert.equal(await count(ai,'ai_booking_operations'),0)
  assert.equal(await count(ai,'ai_booking_audit'),0)
  assert.equal(external,0)
  console.log('PASS device revoked, pilot data isolated, no outbound calls or real payment')
}
run().catch(e=>{console.error(e);process.exitCode=1}).finally(()=>mf.dispose())
