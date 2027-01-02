// Local workerd, actual Rust checkout and projection, isolated ephemeral D1.
'use strict'
process.env.CLOUDFLARE_CF_FETCH_ENABLED = 'false'
process.env.NODE_ENV = 'test'
const assert = require('node:assert/strict')
const {randomUUID,randomBytes}=require('node:crypto')
const fs=require('node:fs')
const path=require('node:path')
const {DatabaseSync}=require('node:sqlite')
const {Miniflare}=require('miniflare')
const local=require('../tests/kepler-local.cjs')
const {query,seedSQL}=require('../tests/travel-seed.cjs')
const folder=path.resolve(process.argv[2])
let external=0
const host='https://kepler-internal.invalid'
const worker=local.worker(folder)
const mf=new Miniflare({workers:[{...worker,bindings:{...worker.bindings,
    PILOT_QUOTE_SEAL_KEY:randomBytes(32).toString('base64url')},
    outboundService:()=>{ ++external; return new Response(null,{status:403}) }}]})

async function schema(name){
  const db=await mf.getD1Database('PILOT_'+name+'_DB','kepler')
  const schema=new DatabaseSync(':memory:')
  try{
    schema.exec(fs.readFileSync(path.join(folder,'empty-'+name+'.sql'),'utf8'))
    const statements=schema.prepare("SELECT sql FROM sqlite_master WHERE type IN ('table','index','trigger') AND name NOT LIKE 'sqlite_%' AND sql IS NOT NULL ORDER BY CASE type WHEN 'table' THEN 0 WHEN 'index' THEN 1 ELSE 2 END").all()
    for(let i=0;i<statements.length;i+=15)await db.batch(statements.slice(i,i+15).map(x=>db.prepare(x.sql)))
    return db
  }finally{schema.close()}
}
async function run(){
  const now=Date.now()
  const hotels=await schema('HOTELS')
  const bookings=await schema('BOOKINGS')
  await hotels.batch(seedSQL(now).map(s=>hotels.prepare(s)))
  const gateway=await mf.getWorker('kepler')
  const {recalculate}=await import('../travel/plan.mjs')
  const {priceEstimate,priceBreakdown}=await import('../pricing/node.mjs')
  const choice=await recalculate({env:{KEPLER:{fetch:r=>gateway.fetch(r.url,{headers:Object.fromEntries(r.headers)})}},signal:new AbortController().signal,turn:{travel:{render:1}},priceEstimate,priceBreakdown},query(now))
  assert.equal(choice.reason,'ready')
  const {offer,input}=choice.choice[0]
  const item=choice.rich.items[0]
  const subject=randomBytes(32).toString('hex'),requestId=randomUUID()
  const draft={v:1,requestId,subject,locale:'ru',input,offer,item,expiresAt:Math.floor(now/1000)+300}
  const recover={v:1,requestId,subject}
  const post=async (name,body,status=200)=>{
    const r=await gateway.fetch(host+'/booking/v1/'+name,{method:'POST',headers:{'content-type':'application/json','x-iumrah-service':'booking-1'},body:JSON.stringify(body)})
    const data=await r.json()
    assert.equal(r.status,status,name+' '+r.status+' '+(data.error||''))
    return data
  }
  const count=async(db,table)=>db.prepare('SELECT count(*) AS n FROM '+table).first('n')
  const other=randomBytes(32).toString('hex')
  const [prepared,retry]=await Promise.all([post('prepare',draft),post('prepare',draft)])
  assert.deepEqual(prepared,retry)
  assert.equal(prepared.totalCents,offer.totalCents)
  assert.equal(prepared.perPersonCents,offer.perPersonCents)
  assert.equal(prepared.expiresAt,draft.expiresAt)
  assert.equal(prepared.currency,'USD')
  assert.ok(/^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(prepared.quoteId))
  const commit={...draft,confirmed:true,quoteId:prepared.quoteId}
  await post('prepare',{...draft,expiresAt:Math.trunc(now/1000)-1},410)
  await post('prepare',{...draft,locale:'xx'},400)
  await post('prepare',{...draft,requestId:randomUUID(),offer:{...offer,totalCents:offer.totalCents+1}},409)
  await post('prepare',{...draft,requestId:randomUUID(),item:{...item,stays:[]}},409)
  await post('prepare',{...draft,locale:'en'},409)
  await post('recover',recover,404)
  await post('commit',{...commit,confirmed:false},409)
  await post('commit',{...commit,subject:other},404)
  await post('commit',{...commit,quoteId:randomUUID()},409)
  await post('commit',{...commit,expiresAt:commit.expiresAt+30},409)
  await post('commit',{...commit,item:{...item,stays:[]}},409)
  assert.equal(await count(bookings,'bookings'),0)
  assert.equal(await count(hotels,'pilgrim_trips'),0)
  assert.equal(await count(hotels,'ios_booking_claims'),0)
  assert.equal(await count(hotels,'iumrah_guest_booking_email_challenges'),0)
  console.log('PASS quote verification, idempotent prepare and denial before explicit confirmation')
  const [outcome,again]=await Promise.all([post('commit',commit),post('commit',commit)])
  const {bookingID,accessToken}=outcome
  assert.ok(/^[a-f0-9]{64}$/.test(accessToken))
  assert.equal(bookingID,outcome.booking.id)
  assert.equal(outcome.trip.bookingID,bookingID)
  assert.equal(outcome.trip.status,'availability_check')
  assert.equal(outcome.booking.status,'AVAILABILITY_CHECK')
  assert.equal(outcome.booking.generatorTrace.quoteId,prepared.quoteId)
  assert.equal(outcome.booking.input.startDate,offer.start)
  assert.equal(outcome.trip.endDate,offer.end)
  assert.equal(Math.round(100*outcome.booking.totalUsd),offer.totalCents)
  assert.equal(outcome.currency,'USD')
  assert.equal(outcome.perPersonCents,offer.perPersonCents)
  assert.equal(outcome.pilotExpiresAt,again.pilotExpiresAt)
  assert.ok(!JSON.stringify(outcome.booking).includes('example.invalid'))
  assert.equal(outcome.booking.pilgrimProfile,undefined)
  assert.equal(outcome.trip.internalNotes,undefined)
  for(const result of [again,await post('commit',commit),await post('recover',recover)]){
    assert.equal(result.bookingID,bookingID)
    assert.equal(result.accessToken===accessToken,true)
    assert.equal(result.trip.tripID,outcome.trip.tripID)
    assert.equal(result.trip.pilgrimID,outcome.trip.pilgrimID)
    assert.equal(result.trip.bookingNumber,outcome.trip.bookingNumber)
    assert.equal(result.pilotExpiresAt,outcome.pilotExpiresAt)
  }
  const singletons=async n=>{
    for(const name of ['bookings','booking_events','pilot_guest_access']) assert.equal(await count(bookings,name),n,name)
    for(const name of ['pilgrims','pilgrim_trips','ios_booking_claims','iumrah_guest_booking_email_challenges']) {
      assert.equal(await count(hotels,name),n,name)
    }
  }
  await singletons(1)
  await post('recover',{...recover,subject:other},404)
  const read=async(path,status=200,who=subject,proof=accessToken)=>{
    const response=await gateway.fetch('https://kepler-pilot.iumrah.app'+path,{
      headers:{'x-iumrah-client':'ios-rust-2.1','x-booking-token':proof,...(who?{'x-pilot-subject':who}:{})}})
    assert.equal(response.status,status)
    return response.json()
  }
  const detail='/api/bookings/'+bookingID
  const trip='/api/catalog/hotels/client/trips/'+bookingID
  assert.deepEqual((await read(detail)).booking,outcome.booking)
  assert.equal((await read(trip)).trip.tripID,outcome.trip.tripID)
  await read(detail,404,null)
  await read(detail,403,other)
  await read(trip,403,subject,'a'.repeat(64))
  await read('/api/catalog/hotels/client/chats/'+bookingID+'/messages',404)
  console.log('PASS concurrent commit, replay, one event, one pilgrim, one trip, scoped reads and wrong proof')
  if(process.env.PILOT_CHECKOUT_CAPTURE){
    fs.writeFileSync(process.env.PILOT_CHECKOUT_CAPTURE,JSON.stringify({...outcome,accessToken:undefined},null,2),{mode:0o600})
  }
  await bookings.prepare('UPDATE pilot_guest_access SET revoked_at=unixepoch()').run()
  await read(detail,403)
  await post('recover',recover,410)
  await post('commit',commit,410)
  await singletons(1)
  // Make the real projection fail AFTER the booking was created in a different
  // D1 database. Only recovery of the previously confirmed request may resume.
  const fresh={...draft,requestId:randomUUID(),locale:'uz-cyrl'}
  const quote=await post('prepare',fresh)
  const second={...fresh,confirmed:true,quoteId:quote.quoteId}
  await hotels.prepare("CREATE TRIGGER pilot_fault BEFORE INSERT ON pilgrim_trips BEGIN SELECT RAISE(ABORT,'temporary fault'); END").run()
  await post('commit',second,503)
  assert.equal(await count(bookings,'bookings'),2)
  assert.equal(await count(hotels,'pilgrim_trips'),1)
  await hotels.prepare('DROP TRIGGER pilot_fault').run()
  const resumed=await post('recover',{...recover,requestId:fresh.requestId})
  assert.notEqual(resumed.bookingID,bookingID)
  assert.equal(resumed.quoteId,quote.quoteId)
  await singletons(2)
  await hotels.prepare('INSERT INTO booking_tombstones(booking_id) VALUES(?)').bind(resumed.bookingID).run()
  await post('recover',{...recover,requestId:fresh.requestId},404)
  await read('/api/bookings/'+resumed.bookingID,403,subject,resumed.accessToken)
  for(const locale of ['uz','ar','en','tr','ms','id'])await post('prepare',{...draft,locale,requestId:randomUUID()})
  await singletons(2)
  // Exercise private Rust contracts with additional synthetic combinations.
  // The gateway catalogue and revalidation are covered in the end-to-end suite.
  for(const kind of ['madinahFirst','makkah','family','single','standard','roomPair']){
    const next=structuredClone(draft)
    next.requestId=randomUUID()
    if(kind==='madinahFirst'){
      next.offer.destination='MED'
      next.offer.returnOrigin='JED'
    }
    if(kind==='makkah'){
      next.offer.returnOrigin='JED'
      next.offer.makkahNights=9
      next.offer.medinaNights=0
      delete next.offer.medinaHotel
      next.input.includeMadinah=false
      next.input.makkahHotel.nights=9
      delete next.input.madinahHotel
      next.item.stays.pop()
      next.input.includeHaramainTrain=false
      next.input.haramainTicketCount=0
    }
    if(kind==='single'){
      next.input.travelers.adults=next.offer.adults=1
      next.input.haramainTicketCount=1
    }
    if(kind==='family'){
      for(const k of ['adults','infants','children']) next.input.travelers[k]=next.offer[k]=1
      next.input.haramainTicketCount=2
    }
    if(kind==='standard'){
      next.input.tier='standard'
      next.item.stays[0].stars=3
    }
    if(kind==='roomPair') next.input.travelers.rooms=next.offer.rooms=2
    const estimate=priceEstimate(next.input)
    next.offer.totalCents=Math.round(estimate.totalPackagePrice*100)
    next.offer.perPersonCents=Math.round(estimate.pricePerPerson*100)
    next.item.lines=priceBreakdown(next.input)
    const permitted=await post('prepare',next)
    const final=await post('commit',{...next,confirmed:true,quoteId:permitted.quoteId})
    assert.deepEqual(final.booking.input.travelers,next.input.travelers,kind)
    assert.equal(final.booking.stay.makkahNights,next.offer.makkahNights,kind)
    assert.equal(final.booking.stay.madinahNights,next.offer.medinaNights,kind)
    assert.equal(final.booking.route.outboundDestination,next.offer.destination,kind)
    assert.equal(final.booking.planId,next.input.tier,kind)
    assert.equal(final.booking.totalUsd*100,next.offer.totalCents,kind)
    if(kind==='single'){
      await bookings.prepare('UPDATE pilot_guest_access SET issued_at=unixepoch()-3600,expires_at=unixepoch() WHERE booking_id=?')
        .bind(final.bookingID).run()
      await post('recover',{...recover,requestId:next.requestId},410)
      await read('/api/bookings/'+final.bookingID,403,subject,final.accessToken)
    }
  }
  await singletons(8)
  console.log('PASS private contract for Madinah first, Makkah only, family, solo, standard and two-room stays')
  for(const name of ['booking_payment_receipts','booking_sms_jobs_v2','booking_push_delivery_v3',
    'iumrah_booking_email_subscriptions','iumrah_accounts'])assert.equal(await count(hotels,name),0,name)
  for(const name of ['booking_creation_delivery_v1','booking_telegram_outbox','booking_telegram_subscriptions']){
    assert.equal(await count(bookings,name),0,name)
  }
  assert.equal(external,0)
  console.log('PASS recovery after interrupted D1 projection, expiry controls, revoked reads, tombstones, eight locales, no delivery or charges')
}
run().catch(e=>{console.error(e);process.exitCode=1}).finally(()=>mf.dispose())
