// Runs the compiled Rust catalog alongside the AI edge. Only disposable local D1 instances.
const {DatabaseSync}=require('node:sqlite')
const {readFileSync, readdirSync, mkdtempSync, rmSync}=require('node:fs')
const {tmpdir}=require('node:os')
const path=require('node:path')
const {execFileSync}=require('node:child_process')
const assert=require('node:assert/strict')
const id='IUM-2099-ABCDEFG'
const origin='https://kepler-pilot.iumrah.app'
const names=['HOTELS','BOOKINGS','FLIGHTS']
function worker(folder) {
  const dir=path.resolve(process.env.PILOT_KEPLER_BUNDLE||folder)
  const settings=JSON.parse(readFileSync(path.join(folder,'wrangler.json'),'utf8'))
  const modules=process.env.PILOT_KEPLER_BUNDLE
    ? ['main.js',...readdirSync(dir).filter(name=>name.endsWith('.wasm'))]
    : ['main.mjs','router.mjs','inventory.mjs','kepler-client/index.js','kepler-client/index_bg.wasm']
  if(process.env.PILOT_KEPLER_BUNDLE) assert.equal(modules.length,2)
  return {
    name:'kepler',compatibilityDate:settings.compatibility_date,modulesRoot:dir,
    modules:modules
      .map(name=>({path:path.join(dir,name),type:name.endsWith('.wasm')?'CompiledWasm':'ESModule'})),
    d1Databases:names.map(n=>'PILOT_'+n+'_DB'),bindings:{PILOT_BOOKING_ID:id},
    outboundService:()=>new Response(null,{status:403})
  }
}

async function populate(mf,folder) {
  const code=mkdtempSync(path.join(tmpdir(),'ai-kepler-'))
  const access=path.join(code,'demo')
  try{
    execFileSync('python3',['-B',path.join(__dirname,'../kepler/demo.py'),access])
    let flight
    for(const name of names){
      const db=await mf.getD1Database('PILOT_'+name+'_DB','kepler')
      const local=new DatabaseSync(':memory:')
      local.exec(readFileSync(path.join(folder,'empty-'+name+'.sql'),'utf8'))
      const schema=local.prepare("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' AND type='table'").all()
      for (let i=0;i<schema.length;i+=20) await db.batch(schema.slice(i,i+20).map(x=>db.prepare(x.sql)))
      const files=[path.join(access,'demo-'+name+'.sql')]
      if(name==='HOTELS') files.unshift(path.join(folder,'catalog-demo.sql'))
      for (const file of files){
        const stmt=readFileSync(file,'utf8').replace(/^--.*$/gm,'').trim().split(/;\s*\n/).filter(s=>s.trim())
        await db.batch(stmt.map(s=>db.prepare(s)))
      }
      if(name==='FLIGHTS') flight=await db.prepare('SELECT number,date_local AS date,time_local AS time,origin,destination FROM pilot_flight_observations').first()
      local.close()
    }
    const token=readFileSync(path.join(access,'guest.txt'),'utf8').trim().split('\n')[1]
    const gateway=await mf.getWorker('kepler')
    const read=async(path,auth=token,status=200)=>{
      const r=await gateway.fetch(origin+path,{headers:{'x-iumrah-client':'ios-rust-2.1',...(auth?{'x-booking-token':auth}:{})}})
      assert.equal(r.status,status,'Kepler '+path.split('?')[0]+' '+r.status)
      return r.json()
    }
    const list=await read('/api/catalog/hotels?city=Makkah',null)
    assert.equal(list.hotels.length,2)
    const detail=await read('/api/catalog/hotels/pilot-wadi',null)
    assert.ok(JSON.stringify(detail).includes('Demo · Wadi'))
    const booking=await read('/api/bookings/'+id)
    assert.equal(booking.booking.id,id)
    const trip=await read('/api/catalog/hotels/client/trips/'+id)
    assert.equal(trip.trip.bookingID,id)
    assert.equal(trip.pilotExpiresAt,booking.pilotExpiresAt)
    const agenda=await read('/api/catalog/hotels/client/trips/'+id+'/itinerary?lang=ru')
    assert.equal(agenda.items.length,1)
    const result=await read('/api/package/flights/detail?'+new URLSearchParams(flight),null)
    assert.ok(result.observedAt && result.detail?.updatedAt,'fresh flight required')
    await read('/api/bookings/'+id,'x'.repeat(43),403)
    if (process.env.PILOT_TEST_EXPORT) {
      require('node:fs').writeFileSync(process.env.PILOT_TEST_EXPORT,JSON.stringify({agenda,booking,trip,result}),{flag:'wx',mode:0o600})
    }
    const db=await mf.getD1Database('PILOT_BOOKINGS_DB','kepler')
    await db.prepare('DELETE FROM pilot_guest_access').run()
    await read('/api/bookings/'+id,token,403)
    console.log('PASS real local Kepler Wasm GET catalog, detail, guest, trip, flight, itinerary, wrong proof and revoked guest')
  }finally{rmSync(code,{recursive:true,force:true})}
}
module.exports={worker,populate}
