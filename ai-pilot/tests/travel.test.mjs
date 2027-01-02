import test from 'node:test'
import assert from 'node:assert/strict'
import {DatabaseSync} from 'node:sqlite'
import {readFileSync} from 'node:fs'
import {seedSQL,query} from './travel-seed.cjs'
import {draft,parseContext,parseTool,plannerTool,shift,airports} from '../travel/intent.mjs'
import {planTrip} from '../travel/plan.mjs'
import {readInventory} from '../kepler/inventory.mjs'
import {priceEstimate,priceBreakdown} from '../pricing/node.mjs'
import {perform} from '../responses.mjs'
import {explain} from '../travel/copy.mjs'
import {Events,initSync,validate_turn} from '../gateway/pkg/kepler_ai_gateway.js'

const read=n=>readFileSync(new URL(n,import.meta.url))
initSync({module:read('../gateway/pkg/kepler_ai_gateway_bg.wasm')})
const ddl=['../../migrations/baseline/HOTELS_DB.sql','../../migrations/local/client_hotels_tables.sql']
  .map(k=>read(k).toString()).join('\n')
const schema=['hotels','hotel_images','hotel_amenities','hotel_price_cache','hotel_room_categories','curated_flight_offers']
  .map(n=>ddl.match(new RegExp('CREATE TABLE IF NOT EXISTS '+n+'\\s*\\([^;]+;'))[0]).join('\n')
const fixture=()=>{
  const now=Date.now(),q=query(now)
  const db=new DatabaseSync(':memory:')
  db.exec(schema)
  for(const sql of seedSQL(now))db.exec(sql)
  let accesses=0
  const store={prepare(sql){
    assert.match(sql,/^SELECT /)
    const s=db.prepare(sql)
    // D1 numbers placeholders from 1. node:sqlite treats ?N as named parameters.
    return {bind(...a){return {all:()=>({success:true,results:s.all(Object.fromEntries(a.map((x,i)=>['?'+(i+1),x])))})}}}
  }}
  const env={KEPLER:{fetch:r=>{accesses++
    assert.equal(r.headers.has('authorization'),false)
    assert.equal(r.headers.has('x-booking-token'),false)
    assert.equal(new URL(r.url).searchParams.size,5)
    return readInventory(r,{PILOT_HOTELS_DB:store})}}}
  const controller=new AbortController()
  const ctx={turn:{locale:'ru',travel:{v:1,query:q}},env,priceEstimate,
    check:async()=>{},signal:controller.signal}
  return {db,q,ctx,controller,accesses:()=>accesses,run:(change={},context)=>{
    ctx.turn.travel={v:1,context,query:{...q,...change}}
    return planTrip(ctx,ctx.turn.travel.query)
  }}
}
const ask=(context,delta)=>draft(context,delta,false,Date.now())

test('Kepler public rates, room occupancy, dated stays, service and cents are recomputed',async t=>{
  const f=fixture();t.after(()=>f.db.close())
  const first=await f.run()
  assert.equal(first.travel.status,'ready')
  const [a,b]=first.travel.offers
  assert.ok(a.totalCents<=b.totalCents)
  assert.equal(a.stops,0)
  assert.ok(first.travel.expiresAt<=Date.now()/1000+900)
  assert.ok(!/provider|fare|nightly|journeyFare|accessToken|supplierCost|price_basis/.test(JSON.stringify(first)))
  const second=await f.run({train:false},first.travel.context)
  assert.equal(parseContext(second.travel.context).draftId,parseContext(first.travel.context).draftId)
  assert.equal(second.travel.revision,2)
  assert.equal(a.totalCents-second.travel.offers[0].totalCents,3*15000)
  assert.equal(f.accesses(),2)
  const third=await f.run({budgetUsd:1},second.travel.context)
  assert.equal(third.travel.status,'overBudget')
  assert.equal(third.travel.offers.length,1)
  assert.match(third.text,new RegExp((a.totalCents/100-1)+' USD'))
  const person=await f.run({budgetUsd:Math.ceil(a.totalCents/300),budgetScope:'person'})
  assert.equal(person.travel.status,'ready')
  assert.equal(person.travel.offers[0].totalCents,a.totalCents)
  const hotel=await f.run({hotelName:'Wadi'})
  assert.equal(hotel.travel.offers.length,1)
  assert.match(hotel.travel.offers[0].makkahHotel,/Wadi/)
  assert.equal((await f.run({minStars:5})).travel.status,'empty')
  const oldParty=await f.run({adults:4})
  assert.equal(oldParty.travel.offers.length,0)
  f.db.exec('UPDATE hotel_price_cache SET quote_adults=4;UPDATE hotel_room_categories SET max_guests=4')
  const family=await f.run({adults:4},oldParty.travel.context)
  assert.equal(family.travel.status,'ready')
  assert.notEqual(family.travel.offers[0].totalCents,a.totalCents)
})
test('shift departure only, duration and date arithmetic, cities and revision identity',()=>{
  const q=query()
  const first=ask(null,{...q,budgetUsd:4000})
  const next=ask(first.q,{shiftStartDays:2,adults:4})
  assert.equal(next.q.end,q.end)
  assert.equal(next.q.start,shift(q.start,2))
  assert.equal(next.q.medinaNights,2)
  assert.equal(next.q.adults,4)
  assert.equal(next.q.revision,2)
  assert.equal(next.q.budgetUsd,4000)
  assert.equal(next.q.draftId,first.q.draftId)
  const clear=ask(next.q,{route:'makkah',clearBudget:true})
  assert.equal(clear.q.train,false)
  assert.equal(clear.q.medinaNights,0)
  assert.equal(clear.q.budgetUsd,undefined)
  const newTrip=ask(clear.q,{reset:true,durationDays:10})
  assert.notEqual(newTrip.q.draftId,first.q.draftId)
  assert.equal(newTrip.reason,'origin')
  assert.equal(newTrip.q.start,undefined)
  const later=ask(newTrip.q,{origin:'NMA',start:'2028-02-26'})
  assert.equal(later.q.end,'2028-03-06')
  assert.equal(later.reason,'party')
  assert.equal(ask(null,{...q,route:'madinahFirst'}).q.route,'madinahFirst')
  assert.equal(ask(null,{...q,medinaNights:9}).reason,'split')
  assert.equal(ask(null,{...q,adults:6}).reason,'rooms')
  assert.equal(ask(null,{...q,infants:4}).reason,'party')
  assert.equal(ask(null,{...q,maxWalkMeters:500}).reason,'access')
  assert.equal(ask(null,{...q,needsAccessibleRoom:true}).reason,'access')
  assert.throws(()=>ask(null,{start:'2027-02-29'}))
  assert.equal(ask(null,{origin:'TAS',start:'2099-12-31',durationDays:6}).reason,'dates')
  assert.equal(ask(first.q,{shiftStartDays:10}).reason,'dates')
  for (const origin of airports) assert.equal(ask(null,{...q,origin}).reason,null)
})

test('stale, invalid, partial and unavailable sources never produce a complete total',async t=>{
  const f=fixture();t.after(()=>f.db.close())
  const {db,ctx}=f
  for (const [sql,status] of [
    ["UPDATE hotel_price_cache SET status='stale'",'stale'],
    ["UPDATE hotel_price_cache SET expires_at='2025-01-02T10:00:00Z'",'stale'],
    ["UPDATE curated_flight_offers SET observed_at='2038-01-01T10:00:00Z'",'stale'],
    ["UPDATE curated_flight_offers SET itinerary_json='{}'",'stale'],
    ["UPDATE curated_flight_offers SET published=0",'empty'],
    ["UPDATE hotels SET status='archived' WHERE city='Madinah'",'partial'],
    ["UPDATE hotel_room_categories SET max_guests=2",'empty'],
    ["DROP TABLE hotel_price_cache",'partial'],
    ["UPDATE hotel_price_cache SET quote_check_in='2031-01-01'",'empty']
  ]){
    db.exec('SAVEPOINT snapshot;'+sql)
    const {travel}=await f.run()
    assert.equal(travel.status,status,sql)
    assert.deepEqual(travel.offers,[])
    assert.equal(travel.expiresAt,undefined)
    db.exec('ROLLBACK TO snapshot; RELEASE snapshot')
  }
  ctx.priceEstimate=()=>({totalPackagePrice:1,pricePerPerson:15,currency:'USD',isEstimated:true,bookingAllowed:false})
  assert.equal((await f.run()).travel.status,'unavailable')
  ctx.env.KEPLER.fetch=async()=>{throw Error('offline')}
  assert.equal((await f.run()).travel.status,'unavailable')
  f.controller.abort()
  await assert.rejects(f.run(),{name:'AbortError'})
})

test('forced direct, genuine one-way combination and no implicit airport substitutions',async t=>{
  const f=fixture();t.after(()=>f.db.close())
  const {db}=f
  assert.equal((await f.run({origin:'BHK'})).travel.status,'empty')
  const pair=db.prepare('SELECT * FROM curated_flight_offers').get()
  const it=JSON.parse(pair.itinerary_json)
  it.legs[0].stops=1
  db.prepare('UPDATE curated_flight_offers SET itinerary_json=?').run(JSON.stringify(it))
  assert.equal((await f.run()).travel.status,'empty')
  assert.equal((await f.run({direct:false})).travel.offers[0].stops,1)
  db.exec('DELETE FROM curated_flight_offers')
  it.legs[0].stops=0
  for(const [i,leg] of it.legs.entries()){
    const row={...pair,id:'single'+i,per_traveler_fare:300,total_fare:900,outbound_date:i?f.q.end:f.q.start,
      outbound_origin:leg.origin,outbound_destination:leg.destination,inbound_date:null,inbound_origin:null,inbound_destination:null,
      itinerary_json:JSON.stringify({...it,id:'leg'+i,price:{...it.price,amount:900},legs:[leg]})}
    const names=Object.keys(row)
    db.prepare('INSERT INTO curated_flight_offers ('+names.join(',')+') VALUES ('+names.map(()=>'?').join(',')+')').run(...Object.values(row))
  }
  assert.equal((await f.run()).travel.status,'ready')
  db.exec("DELETE FROM curated_flight_offers WHERE id='single1'")
  assert.equal((await f.run()).travel.status,'empty')
})

test('only positive, published amenity matches across every city and no implicit accessibility claim',async t=>{
  const f=fixture();t.after(()=>f.db.close())
  assert.equal((await f.run({amenity:'wifi'})).travel.offers.length,2)
  const parking=await f.run({amenity:'parking'})
  assert.equal(parking.travel.offers.length,1)
  assert.match(parking.travel.offers[0].makkahHotel,/Wadi/)
  f.db.exec("INSERT INTO hotel_amenities SELECT id, 'No shuttle service', 4 FROM hotels")
  assert.equal((await f.run({amenity:'shuttle'})).travel.status,'empty')
  f.db.exec("DELETE FROM hotel_amenities WHERE hotel_id='pilot-noor'")
  assert.equal((await f.run({amenity:'wifi'})).travel.status,'empty')
  const before=f.accesses()
  assert.equal((await f.run({needsAccessibleRoom:true})).travel.status,'clarify')
  assert.equal(f.accesses(),before)
})
const toolCall=fields=>({
  type:'function_call',namespace:'iumrah',name:'plan_trip',call_id:'trip_123',arguments:JSON.stringify(
    {...Object.fromEntries(plannerTool.parameters.required.map(k=>[k,null])),...fields})
})
test('tool scope, date fidelity, unexpected identifiers, invalid fields and tampered context',()=>{
  const q=query()
  for(const x of [{total:10},{bookingId:'abc'},{adults:0},{start:'2027-02-29'},{children:9},{rooms:99},{amenity:'any'},
    {origin:'ABC'},{budgetUsd:0},{hotelName:'<a>'},{train:'true'},{route:'auto'},{end:'2027-20-01'}])
    assert.throws(()=>parseTool(toolCall({...q,...x})))
  assert.throws(()=>parseTool({call_id:'x',arguments:'{}'}))
  const prior=ask(null,q).q
  assert.deepEqual(parseContext(JSON.stringify(prior)),prior)
  for(const x of [{draftId:'fake'},{revision:0},{revision:'1'},{nights:9},{cost:0},{approval:true}])
    assert.throws(()=>parseContext(JSON.stringify({...prior,...x})))
  const t={v:1,runId:crypto.randomUUID(),locale:'ru',mode:'chat',messages:[{role:'user',text:'test'}],travel:{v:1,query:{...q,amenity:'wifi'}}}
  assert.ok(validate_turn(JSON.stringify(t)))
  assert.equal(validate_turn(JSON.stringify({...t,travel:{v:1,query:{...q,perPersonCents:1}}})),'')
})
test('conversational tool -> clarify -> complete -> independent date correction with no replayed prices',async t=>{
  const f=fixture();t.after(()=>f.db.close())
  const ctx=f.ctx
  ctx.provider={model:'test',accessToken:'test-only'}
  let previous
  for(const [question,patch,status] of [
    ['Хочу с родителями на умру на 10 дней',{durationDays:10},'clarify'],
    ['Из Ташкента втроём, один номер, в Медине 2 ночи, сначала Мекка. '+f.q.start,{...f.q},'ready'],
    ['Сдвинь вылет на 2 дня, обратно как было',{shiftStartDays:2},'empty']
  ]){
    const runId=crypto.randomUUID(),events=new Events(runId)
    const frames=[]
    ctx.turn={v:1,mode:'chat',locale:'ru',runId,messages:[{role:'user',text:question}],travel:{v:1,context:previous?.context}}
    ctx.inference=async(_,opts)=>{
      const req=JSON.parse(opts.body)
      assert.equal(req.tools[0].tools[1].name,'plan_trip')
      assert.equal(req.store,false)
      assert.doesNotMatch(req.instructions,/totalCents|draftId|supplier|Wadi/)
      assert.equal(req.input.at(-1).content,question)
      const event={type:'response.completed',response:{model:'test',status:'completed',output:[toolCall(patch)]}}
      return new Response('data: '+JSON.stringify(event)+'\n\n',{headers:{'Content-Type':'text/event-stream'}})
    }
    ctx.emit=e=>frames.push(JSON.parse(events.push(JSON.stringify(e))))
    ctx.emit({type:'start'});await perform(ctx);ctx.emit({type:'done'});events.free()
    assert.deepEqual(frames.map(x=>x.type),['start','search','travel','delta','done'])
    const result=frames[2].travel
    assert.equal(result.status,status)
    if(previous){
      assert.equal(result.revision,previous.revision+1)
      assert.equal(parseContext(result.context).draftId,parseContext(previous.context).draftId)
    }
    if(status==='empty'){
      assert.equal(parseContext(result.context).end,f.q.end)
      assert.equal(result.offers.length,0)
    }
    previous=result
  }
})
test('all reason messages localized, whole-party gaps and train scope',()=>{
  const languages=['ru','en','ar','uz','uz-cyrl','tr','id','ms']
  const reasons=['origin','dates','party','rooms','route','split','access','stale','unavailable','partial','empty','direct','capacity','hotel','ready','overBudget']
  for(const lang of languages){
    const q={...query(),train:true,budgetScope:'person',budgetUsd:1000}
    const rows=reasons.map(k=>explain(lang,k,q,[{totalCents:400025}]))
    assert.equal(new Set(rows).size,16)
    assert.ok(rows.every(s=>s.length>12&&!/https?:|\{gap\}|undefined/.test(s)))
    assert.ok(rows.at(-1).includes('1000.25 USD'))
    assert.ok(explain(lang,'ready',q).length>explain(lang,'ready',{...q,train:false}).length)
  }
})

const decorated=(f,query=f.q,breakdown=priceBreakdown)=>planTrip({...f.ctx,priceBreakdown:breakdown,
  turn:{locale:'ru',travel:{v:1,render:1,query}}},query)

test('native render is opt-in, stable on the wire, metadata is bounded to catalogue facts',async t=>{
  const f=fixture();t.after(()=>f.db.close())
  assert.equal((await f.run()).travel.rich,undefined)
  f.db.exec(`INSERT INTO hotel_images (id,hotel_id,object_key,source_url,is_cover)
    VALUES ('cover-A','pilot-wadi','private-key','https://test.invalid/untrusted',1)`)
  const {travel}=await decorated(f)
  const item=travel.rich.items[0]
  assert.equal(item.id,travel.offers[0].id)
  assert.equal(item.stays[0].photo,'/api/catalog/hotels/pilot-wadi/images/cover-A')
  assert.equal(item.stays[0].distanceMeters,undefined)
  assert.ok(!JSON.stringify(travel).match(/object_key|private-key|source_url|https?:|itinerary_json|fare|supplierCost|markup/))
  for(const name of ['../bad','x?token','https://test.invalid','x..y','team/a']){
    f.db.prepare('UPDATE hotel_images SET id=?').run(name)
    assert.equal((await decorated(f)).travel.rich.items[0].stays[0].photo,undefined)
  }
  f.db.exec("UPDATE hotel_room_categories SET display_name='<bad>'")
  const raw=JSON.parse(f.db.prepare('SELECT itinerary_json FROM curated_flight_offers').get().itinerary_json)
  raw.legs[0].airline='bad\u202eexample'
  raw.legs[0].baggage='x'.repeat(121)
  f.db.prepare('UPDATE curated_flight_offers SET itinerary_json=?').run(JSON.stringify(raw))
  const safe=(await decorated(f)).travel.rich.items[0]
  assert.equal(safe.legs[0].carrier,undefined)
  assert.equal(safe.legs[0].baggage,undefined)
  assert.equal(safe.stays[0].room,undefined)
})

test('missing, untrusted or unreconciled itemization preserves a total without false line items',async t=>{
  const f=fixture();t.after(()=>f.db.close())
  for(const fn of [()=>null,()=>{throw Error('offline')},()=>[{kind:'visa',cents:489000}],
    ()=>[{kind:'flight_roundtrip',cents:300000},{kind:'makkah_hotel',cents:189000}],
    ()=>[{kind:'internal',cents:489000}],x=>priceBreakdown(x).map(l=>({...l,cents:l.cents+1})),
    x=>[...priceBreakdown(x),{kind:'visa',cents:0}]]){
    const {travel}=await decorated(f,f.q,fn)
    assert.equal(travel.offers[0].totalCents,489000)
    for(const item of travel.rich.items) {
      assert.deepEqual(item.lines,[])
      assert.equal(item.linesUnavailable,true)
    }
  }
  const {travel}=await decorated(f,f.q,x=>priceBreakdown(x).map(l=>({...l,hidden:'raw-supplier'})))
  assert.doesNotMatch(JSON.stringify(travel.rich),/raw-supplier/)
  assert.ok(travel.rich.items[0].lines.length>=6)
})

test('train reprices, star and amenity constraints filter actual rich options, stale and missing return no actions',async t=>{
  const f=fixture();t.after(()=>f.db.close())
  const {travel}=await decorated(f,{...f.q,train:false,minStars:4,amenity:'parking'})
  assert.equal(travel.offers.length,1)
  assert.equal(travel.rich.items[0].stays[0].id,'pilot-wadi')
  assert.equal(travel.offers[0].totalCents,444000)
  assert.equal(travel.rich.items[0].lines.some(l=>l.kind==='haramain_train_addon'),false)
  assert.equal((await decorated(f,{...f.q,minStars:5})).travel.rich,undefined)
  f.db.exec("UPDATE hotel_price_cache SET status='stale'")
  const stale=await decorated(f)
  assert.equal(stale.travel.status,'stale')
  assert.equal(stale.travel.rich,undefined)
  f.db.exec("UPDATE hotel_price_cache SET status='fresh'; UPDATE hotels SET lifecycle_state='draft'")
  const unpublished=await decorated(f)
  assert.equal(unpublished.travel.rich,undefined)
  assert.equal(unpublished.travel.offers.length,0)
})

test('D1 compatibility: unavailable optional migration suppresses rich selection instead of advertising a dead action',async t=>{
  const {remember}=await import('../travel/drafts.mjs')
  const f=fixture();t.after(()=>f.db.close())
  const {travel}=await decorated(f)
  const db=new DatabaseSync(':memory:');t.after(()=>db.close())
  db.exec(read('../schema.sql').toString().split('-- Optional 04 migration')[0])
  await remember({AI_DB:db},crypto.randomUUID(),{},travel)
  assert.equal(travel.rich,undefined)
  assert.equal(travel.offers.length,2)
  assert.equal(travel.status,'ready')
})
