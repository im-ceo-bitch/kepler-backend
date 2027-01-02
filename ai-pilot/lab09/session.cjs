'use strict'
// This file is a host-only, local test fixture. It is not a Worker entrypoint.
// The host supplies published sample inventory, never a quote or booking record.
process.env.CLOUDFLARE_CF_FETCH_ENABLED='false'
process.env.WRANGLER_SEND_METRICS='false'
process.env.NODE_ENV='test'
const {randomBytes,randomUUID,createHash}=require('node:crypto')
const {readFileSync,readdirSync}=require('node:fs')
const {DatabaseSync}=require('node:sqlite')
const {join}=require('node:path')
const {Miniflare}=require(process.env.IUMRAH_LAB_MINIFLARE||'miniflare')
const {fixtureRows,defaultQuery,localDay}=require('./seed.cjs')

const root=join(__dirname,'..')
const json=file=>JSON.parse(readFileSync(file,'utf8'))
const cfg=json(join(root,'wrangler.example.jsonc'))
const lang=new Set(['ru','en','ar','uz','uz-cyrl','tr','id','ms'])
const raw=f=>readFileSync(f,'utf8')
const iso=second=>new Date(second*1000).toISOString()
const now=()=>Math.floor(Date.now()/1000)
class LabError extends Error {
  constructor(code,status=400){super(code);this.code=code;this.status=status}
}
const requireThat=(ok,code='invalid',status=400)=>{if(!ok)throw new LabError(code,status)}
const changed=ok=>requireThat(ok,'changed',409)
const verify=ok=>requireThat(ok,'unavailable',503)
const matches=(a,b)=>a.quoteId===b.quoteId && a.requestId===b.requestId &&
  a.totalCents===b.totalCents && a.perPersonCents===b.perPersonCents &&
  a.offerId===b.offerId && a.currency==='USD' && b.currency==='USD' && a.sandbox && b.sandbox

function worker(name,dir,main,compatibilityDate,d1Databases,outboundService) {
  const wasm=readdirSync(dir).filter(n=>n.endsWith('.wasm')).sort()
  verify(wasm.length===(name==='gateway'?2:1))
  const modules=[main,...wasm].map(n=>({path:join(dir,n),type:n===main?'ESModule':'CompiledWasm'}))
  return {name,modulesRoot:dir,modules,compatibilityDate,d1Databases,outboundService}
}

async function schema(db,path) {
  const tmp=new DatabaseSync(':memory:')
  try {
    tmp.exec(raw(path))
    const ddl=tmp.prepare("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' AND type IN ('table','index') ORDER BY type DESC").all()
    // D1 exec expects one statement per line. Import only schema from the
    // bundled empty databases. Skip file data and comments, preserve literals.
    const lines=ddl.map(({sql})=>{
      const clean=sql.replace(/^[ \t]*--[^\r\n]*/gm,'')
      verify(!/--|\/\*/.test(clean) && !(clean.match(/'(?:[^']|'')*'|"(?:[^"]|"")*"/g)||[]).some(s=>/[\r\n]/.test(s)))
      return clean.replace(/[\r\n]/g,' ')+';'
    })
    for(let i=0;i<lines.length;i+=24) await db.exec(lines.slice(i,i+24).join('\n'))
  } finally {tmp.close()}
}
async function installHotels(db,started) {
  const data=fixtureRows(defaultQuery(started),started)
  const args=[]
  for(const h of [...data.makkah.rows,...data.medina.rows]) {
    args.push(db.prepare("INSERT INTO hotels(id,slug,name,city,stars,status,lifecycle_state) VALUES(?,?,?,?,?,'published','published')")
      .bind(h.id,h.id,h.name,h.city,h.stars))
    for(const [i,value] of h.amenities.entries())
      args.push(db.prepare('INSERT INTO hotel_amenities(hotel_id,amenity,position) VALUES(?,?,?)').bind(h.id,value,i))
    args.push(db.prepare("INSERT INTO hotel_room_categories(id,hotel_id,category,display_name,max_guests,bed_configuration,position,active) VALUES(?,?,'QUADRUPLE',?,?,'4 single',1,1)")
      .bind(h.id+'-quad',h.id,h.room,h.capacity))
    args.push(db.prepare("INSERT INTO hotel_price_cache(hotel_id,price_basis,nightly_price_usd,status,fetched_at,expires_at) VALUES(?,'nightly',?,'fresh',?,?)")
      .bind(h.id,h.nightly,iso(h.observedAt),iso(h.expiresAt)))
  }
  await db.batch(args)
}

// Materialize the deterministic timetable only for the requested flight pair.
// A repeated route/date may not replace any row used by another quote.
async function installFlight(db,q,started) {
  const a=q.route==='madinahFirst'?'MED':'JED', b=q.route==='makkahFirst'?'MED':'JED'
  const leg=(l,origin,destination)=>({origin,destination,flight_number:l.number,stops:l.stops,airline:l.carrier,
    baggage:l.baggage,departure_at:iso(l.dep),arrival_at:iso(l.arr)})
  for(const f of fixtureRows(q,started).flights.rows) {
    const stamp=iso(f.observedAt)
    const info={id:f.id,observed_at:stamp,price:{currency:'USD',status:'verified',amount:f.fare},
      legs:[leg(f.out,q.origin,a),leg(f.home,b,q.origin)]}
    await db.prepare("INSERT INTO curated_flight_offers(id,source_candidate_id,source_provider,outbound_origin,outbound_destination,outbound_date,inbound_origin,inbound_destination,inbound_date,itinerary_json,total_fare,per_traveler_fare,currency,traveler_count,observed_at,published,created_at,updated_at) VALUES(?,?,'lab09',?,?,?,?,?,?,?,?,?,'USD',1,?,1,?,?) ON CONFLICT(id) DO NOTHING")
      .bind(f.id,f.id,q.origin,a,q.start,b,q.origin,q.end,JSON.stringify(info),f.fare,f.fare,stamp,stamp,stamp).run()
  }
}

async function openSession(base) {
  const dir=join(base,'Kepler'), started=Date.now()
  const inventory=await import('../travel/intent.mjs')
  let outbound=0
  const deny=()=>{outbound++;return new Response(null,{status:403})}
  const edge=worker('gateway',join(base,'Gateway'),'index.js',cfg.compatibility_date,['AI_DB'],deny)
  edge.bindings={...cfg.vars,PILOT_VOICE_MODE:'off',PILOT_DAILY_MODEL_CALLS:'0',PILOT_BOOKING_MODE:'sandbox-v1'}
  edge.compatibilityFlags=cfg.compatibility_flags
  edge.serviceBindings={KEPLER:'kepler'}
  const dbNames=['PILOT_HOTELS_DB','PILOT_BOOKINGS_DB','PILOT_FLIGHTS_DB']
  const kepler=worker('kepler',join(base,'KeplerBundle'),'main.js',json(join(dir,'wrangler.json')).compatibility_date,dbNames,deny)
  kepler.bindings={PILOT_QUOTE_SEAL_KEY:randomBytes(32).toString('base64url')}
  const mf=new Miniflare({host:'127.0.0.1',port:0,d1Persist:false,workers:[edge,kepler]})
  try {
    const ai=await mf.getD1Database('AI_DB','gateway')
    const hotels=await mf.getD1Database('PILOT_HOTELS_DB','kepler')
    const bookings=await mf.getD1Database('PILOT_BOOKINGS_DB','kepler')
    await Promise.all([
      (async()=>{await schema(ai,join(root,'schema.sql')); await schema(ai,join(root,'owner/schema.sql'))})(),
      schema(hotels,join(dir,'empty-HOTELS.sql')),schema(bookings,join(dir,'empty-BOOKINGS.sql'))
    ])
    if(!(await hotels.prepare("SELECT 1 FROM sqlite_master WHERE name='pilot_checkout'").first()))
      await schema(hotels,join(root,'kepler/pilot-checkout.sql'))
    await installHotels(hotels,started)
    let token
    async function post(route,payload,stream=false) {
      const response=await mf.dispatchFetch(cfg.vars.PILOT_ORIGIN+'/v1/'+route,{
        method:'POST',headers:{'content-type':'application/json',...(token?{authorization:'Bearer '+token}:{})},
        body:JSON.stringify(payload),redirect:'manual'})
      verify(outbound===0)
      if(!response.ok) {
        const {error}=await response.json()
        throw new LabError(error,response.status)
      }
      return stream?response.text():response.json()
    }
    const alphabet='ABCDEFGHJKLMNPQRSTUVWXYZ23456789'
    const code=[...randomBytes(12)].map(x=>alphabet[x%32]).join('')
    await ai.prepare('INSERT INTO ai_devices(id,code_hash,expires) VALUES(?,?,unixepoch()+300)')
      .bind(randomUUID(),createHash('sha256').update(code).digest('base64url')).run()
    const pairing=await post('pair',{code})
    token=pairing.token
    verify(token?.length===43 && (await post('session',{})).modelReady===false)
    const s={epoch:randomUUID(),version:0,today:localDay(started),lastStart:localDay(started,180),defaults:defaultQuery(started),
      expiresAt:Math.min(pairing.expiresAt,now()+14300),query:null,travel:null,text:'',prepared:null,records:[],selected:null,locale:'ru'}
    let choice=null, committed=false
    const op=(action,payload={})=>post('booking/'+action,{v:1,...payload})

    async function sync() {
      if(now()>=s.expiresAt){s.prepared=null;s.records=[];s.selected=null;s.travel=null;choice=null;return s}
      const list=await op('list')
      verify(list.sandbox && Array.isArray(list.records))
      s.records=list.records
      if(s.selected) s.selected=s.records.find(r=>r.bookingID===s.selected.bookingID)??null
      const restored=s.prepared && s.records.find(r=>r.requestId===s.prepared.requestId)
      if(restored){
        verify(matches(s.prepared,restored))
        s.selected=restored; s.prepared=null; committed=true; choice=null; s.version++
      }
      if(s.prepared && now()>=s.prepared.expiresAt){s.prepared=null;choice=null;s.travel=null;s.text='';s.version++}
      return s
    }
    async function search(query,locale) {
      requireThat(lang.has(locale))
      let valid
      try {valid=inventory.draft(null,query,true,Date.now())} catch {throw new LabError('invalid')}
      requireThat(!valid.reason && !('durationDays' in query) && !('hotelName' in query))
      await installFlight(hotels,valid.q,started)
      const request={v:1,runId:randomUUID(),locale,mode:'chat',messages:[{role:'user',text:'Kepler'}],
        travel:{v:1,render:1,query,...(s.travel&&!committed?{context:s.travel.context}:{})}}
      const lines=(await post('turn',request,true)).trim().split('\n').map(x=>JSON.parse(x))
      verify(lines.every((e,i)=>e.v===1&&e.seq===i+1&&e.runId===request.runId))
      if(lines.at(-1)?.type==='error') throw new LabError(lines.at(-1).code,503)
      verify(lines.map(e=>e.type).join('/')==='start/search/travel/delta/done')
      const travel=lines[2].travel
      verify(travel.source==='pilot' && (!travel.offers.length || travel.rich?.items.length===travel.offers.length))
      Object.assign(s,{query,locale,travel,text:lines[3].text,selected:null,prepared:null})
      choice=null; committed=false; s.version++
    }
    async function prepare(offerId) {
      const t=s.travel
      changed(t?.rich && !committed && !s.prepared)
      const offer=t.offers.find(o=>o.id===offerId)
      changed(offer && (!choice || choice.offerId===offerId))
      if(!choice){
        const req={v:1,requestId:randomUUID(),offerId,revision:t.revision,draftId:t.rich.draftId,context:t.context}
        const receipt=await post('travel/select',req)
        verify(receipt.offerId===offerId && receipt.totalCents===offer.totalCents)
        choice={...req,requestId:receipt.requestId,receiptId:receipt.receiptId,locale:s.locale}
      }
      const ready=await op('prepare',choice)
      verify(ready.state==='ready' && ready.sandbox && ready.offerId===offer.id && ready.totalCents===offer.totalCents &&
        ready.perPersonCents===offer.perPersonCents && ready.currency==='USD')
      s.prepared=ready;s.version++
    }
    async function commit({quoteId,confirmed}) {
      requireThat(confirmed===true)
      changed(choice && s.prepared?.quoteId===quoteId)
      const record=await op('commit',{...choice,quoteId,confirmed})
      verify(record.state==='booked' && matches(s.prepared,record))
      // Require a second independent read. A lost acknowledgment can be
      // recovered by /state with the same request ID and no second commit.
      const status=await op('status',{bookingID:record.bookingID})
      verify(matches(record,status) && status.trip.bookingID===record.bookingID)
      await sync()
      verify(s.selected?.bookingID===status.bookingID)
    }
    async function request(action,b) {
      if(action==='state')return sync()
      changed(b.epoch===s.epoch && b.version===s.version)
      requireThat(now()<s.expiresAt,'expired',410)
      if(action==='search') {
        // A new query must never silently discard a pending confirmation.
        changed(!s.prepared)
        await search(b.query,b.locale??s.locale)
      }
      else if(action==='prepare') await prepare(b.offerId)
      else if(action==='cancel') {
        changed(s.prepared && s.prepared.quoteId===b.quoteId)
        const cancellation=await op('cancel',{requestId:s.prepared.requestId,quoteId:b.quoteId})
        verify(cancellation.state==='cancelled')
        s.prepared=null;choice=null;s.version++
        try {await search(s.query,s.locale)} catch(e) {s.travel=null;s.text='';throw e}
      }
      else if(action==='commit') await commit(b)
      else if(action==='status') {
        changed(s.records.some(r=>r.bookingID===b.bookingID))
        const record=await op('status',{bookingID:b.bookingID})
        verify(record.bookingID===b.bookingID && record.state==='booked')
        s.selected=record; s.version++
      }
      else throw new LabError('missing',404)
      return action==='commit'?s:sync()
    }
    return {request,revision:()=>({epoch:s.epoch,version:s.version}),close:()=>mf.dispose(),
      // Tests only. No database handles or diagnostic methods are routed to HTTP.
      async counts() {
        const count=async(db,table)=>(await db.prepare('SELECT count(*) AS n FROM '+table).first()).n
        return {outbound,bookings:await count(bookings,'bookings'),events:await count(bookings,'booking_events'),
          trips:await count(hotels,'pilgrim_trips'),usage:await count(ai,'ai_generation_budget')}
      }}
  } catch(error) {await mf.dispose();throw error}
}
module.exports={openSession,LabError,requireThat}
