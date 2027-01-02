// Local integration only: node tests/travel-worker.cjs <gateway bundle> <Kepler pilot directory>.
// Optional PILOT_KEPLER_BUNDLE points at the compiled Kepler module pair.
// TRAVEL_CAPTURE writes a fresh synthetic response file only after all checks pass.
'use strict'
process.env.CLOUDFLARE_CF_FETCH_ENABLED = 'false'
process.env.NODE_ENV = 'test'
const assert = require('node:assert/strict')
const { createHash, randomUUID } = require('node:crypto')
const { readFileSync, readdirSync, writeFileSync } = require('node:fs')
const { DatabaseSync } = require('node:sqlite')
const path = require('node:path')
const { Miniflare } = require('miniflare')
const local = require('./kepler-local.cjs')
const { seedSQL, query } = require('./travel-seed.cjs')

const root = path.resolve(__dirname, '..')
const bundle = path.resolve(process.argv[2])
const kepler = path.resolve(process.argv[3])
const cfg = JSON.parse(readFileSync(path.join(root, 'wrangler.example.jsonc'), 'utf8'))
const modules = readdirSync(bundle).filter(f => f.endsWith('.wasm'))
assert.equal(modules.length, 2, 'Expected the gateway and pricing Wasm modules')
let outbound = 0
const deny = () => {
  ++outbound
  return new Response(null, { status:403 })
}
const gateway = {
  name:'gateway', compatibilityDate:cfg.compatibility_date, compatibilityFlags:cfg.compatibility_flags,
  bindings:cfg.vars, d1Databases:['AI_DB'], modulesRoot:bundle,
  modules:[{path:path.join(bundle, 'index.js'), type:'ESModule'},
    ...modules.map(f => ({path:path.join(bundle, f), type:'CompiledWasm'}))],
  outboundService:deny, serviceBindings:{KEPLER:'kepler'}
}
// No guest trip, booking token, remote provider or production database.
const inventory = {
  ...local.worker(kepler), bindings:{}, d1Databases:['PILOT_HOTELS_DB'], outboundService:deny
}
const mf = new Miniflare({workers:[gateway, inventory]})

async function seed(now) {
  const ai = await mf.getD1Database('AI_DB', 'gateway')
  for (const file of ['schema.sql','owner/schema.sql']) {
    const sql = readFileSync(path.join(root, file),'utf8').replace(/^--.*$/gm,'')
    await ai.batch(sql.split(';').filter(q => q.trim()).map(q => ai.prepare(q)))
  }
  const db = await mf.getD1Database('PILOT_HOTELS_DB', 'kepler')
  const schema = new DatabaseSync(':memory:')
  try {
    schema.exec(readFileSync(path.join(kepler, 'empty-HOTELS.sql'), 'utf8'))
    const ddl = schema.prepare("SELECT sql FROM sqlite_master WHERE type='table' AND name=?")
    const tables = ['hotels','hotel_images','hotel_amenities','hotel_room_categories','hotel_price_cache','curated_flight_offers']
    await db.batch(tables.map(name => db.prepare(ddl.get(name).sql)))
  } finally { schema.close() }
  await db.batch(seedSQL(now).map(sql => db.prepare(sql)))
  return ai
}

async function run() {
  const now = Date.now()
  const q = query(now)
  const db = await seed(now)
  const post = (name, body, token) => mf.dispatchFetch(cfg.vars.PILOT_ORIGIN+'/v1/'+name, {
    method:'POST', headers:{'content-type':'application/json', ...(token?{authorization:'Bearer '+token}:{})},
    body:JSON.stringify(body)
  })
  const manual = () => ({
    v:1, runId:randomUUID(), mode:'chat', locale:'ru',
    messages:[{role:'user', text:'Подобрать поездку по параметрам'}], travel:{v:1,query:q}
  })
  assert.equal((await post('turn',manual())).status,401)
  const code = 'ABCD-EFGH-JKLM'
  const digest = createHash('sha256').update(code.replaceAll('-','')).digest('base64url')
  await db.prepare('INSERT INTO ai_devices(id,code_hash,expires) VALUES(?,?,unixepoch()+120)')
    .bind(randomUUID(),digest).run()
  const paired = await post('pair',{code})
  assert.equal(paired.status,200)
  const {token} = await paired.json()
  assert.equal(token.length,43)
  const session = await post('session',{},token)
  assert.equal((await session.json()).modelReady,false)

  // Only the private service binding can ask for the raw projections.
  const suffix = '/inventory/v1?'+new URLSearchParams({
    origin:q.origin,destination:'JED',start:q.start,returnOrigin:'MED',end:q.end
  })
  const internal = 'https://kepler-internal.invalid'+suffix
  const service = {'x-iumrah-service':'travel-1'}
  const client = {'x-iumrah-pilot':'Bearer '+token, 'x-iumrah-client':'ios-rust-2.1'}
  const worker = await mf.getWorker('kepler')
  const allowed = await worker.fetch(internal,{headers:service})
  assert.equal(allowed.status,200)
  const projection = await allowed.json()
  assert.equal(projection.v,1)
  for (const [key,count] of [['flights',1],['makkah',2],['medina',1]]) {
    assert.equal(projection[key].state,'ok',key)
    assert.equal(projection[key].rows.length,count,key)
  }
  assert.equal(projection.flights.rows[0].fare,475)
  assert.equal((await worker.fetch(internal,{headers:client})).status,404)
  for (const url of [internal, 'https://'+cfg.vars.KEPLER_HOST+suffix, cfg.vars.PILOT_ORIGIN+suffix]) {
    assert.equal((await mf.dispatchFetch(url,{headers:{...client,...service}})).status,404)
  }
  console.log('PASS private Kepler inventory on disposable D1, blocked at every phone-facing origin')

  const tampered = manual()
  tampered.travel.query = {...q, totalCents:1}
  const rejected = await post('turn',tampered,token)
  assert.equal(rejected.status,400)
  assert.equal((await db.prepare('SELECT count(*) AS n FROM ai_runs').first()).n,0)
  console.log('PASS client-supplied travel price rejected before any run was created')

  const old = await post('turn',manual(),token)
  const legacyTravel=(await old.text()).trim().split('\n').map(JSON.parse).find(e=>e.type==='travel')?.travel
  assert.equal(legacyTravel?.status,'ready')
  assert.equal(legacyTravel.rich,undefined)
  const turn = manual()
  turn.travel.render=1
  const response = await post('turn',turn,token)
  assert.equal(response.status,200)
  assert.match(response.headers.get('content-type')||'',/^application\/x-ndjson/)
  const raw = await response.text()
  const events = raw.trim().split('\n').map(JSON.parse)
  assert.deepEqual(events.map(e=>e.type),['start','search','travel','delta','done'])
  for (const [i,e] of events.entries()) {
    assert.equal(e.v,1)
    assert.equal(e.seq,i+1)
    assert.equal(e.runId,turn.runId)
  }
  const trip = events[2].travel
  assert.equal(trip.status,'ready')
  assert.ok(trip.offers.length>=1 && trip.offers.length<=3)
  assert.equal(trip.source,'pilot')
  assert.ok(trip.expiresAt>trip.observedAt)
  let previous = 0
  for (const offer of trip.offers) {
    assert.equal(offer.outbound,'DM101')
    assert.equal(offer.inbound,'DM102')
    assert.equal(offer.destination,'JED')
    assert.equal(offer.returnOrigin,'MED')
    assert.equal(offer.stops,0)
    assert.equal(offer.makkahNights,7)
    assert.equal(offer.medinaNights,2)
    assert.ok(['Demo · Safa','Demo · Wadi'].includes(offer.makkahHotel))
    assert.equal(offer.medinaHotel,'Demo · Noor')
    assert.ok(Number.isSafeInteger(offer.totalCents) && offer.totalCents>0 && offer.totalCents>=previous)
    assert.ok(Number.isSafeInteger(offer.perPersonCents))
    assert.ok(Math.abs(offer.perPersonCents*q.adults-offer.totalCents)<=q.adults)
    previous = offer.totalCents
  }
  assert.ok(events[3].text.trim().length>0)
  assert.ok(!raw.includes(token) && !raw.includes(code))
  const context = JSON.parse(trip.context)
  for (const [k,v] of Object.entries(q)) assert.equal(context[k],v,k)
  const receipt=await require('./rich-worker.cjs')({db,hotelDB:await mf.getD1Database('PILOT_HOTELS_DB','kepler'),
    turn,trip,post,context,token})
  assert.equal((await post('leave',{},token)).status,200)
  assert.equal((await post('turn',manual(),token)).status,401)
  assert.equal((await post('travel/select',{},token)).status,401)
  for (const table of ['ai_travel_drafts','ai_devices','ai_runs','ai_receipts']) {
    assert.equal((await db.prepare('SELECT count(*) AS n FROM '+table).first()).n,0)
  }
  assert.equal(outbound,0)
  if(process.env.TRAVEL_RECEIPT) writeFileSync(process.env.TRAVEL_RECEIPT,JSON.stringify(receipt)+'\n',{flag:'wx',mode:0o600})
  if (process.env.TRAVEL_CAPTURE) {
    writeFileSync(process.env.TRAVEL_CAPTURE,raw,{flag:'wx',mode:0o600})
  }
  console.log('PASS manual travel with model off, priced offers, ordered stream, revoked access, no outbound calls')
}

run().finally(() => mf.dispose()).catch(err => {console.error(err); process.exitCode=1})
