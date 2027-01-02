// Disposable internal acceptance probe. No fetch handler, routes or external
// network. Bind PILOT to the private gateway and AI_DB to its TEST D1.
// Arm with exactly one 'ready' row in the dedicated ai_pilot_qa table.
// Never grant this probe credentials or deploy it to a production service.
const release = 'ios-rust-2.1'
const api = 'https://ai-pilot.iumrah.app'
const data = 'https://kepler-pilot.iumrah.app/api/catalog/hotels'
const admin = 'https://superadmin.iumrah.app'
const alnum = 'ABCDEFGHJKLMNPQRSTUVWXYZ23456789'
const sha = async v=>btoa(String.fromCharCode(...new Uint8Array(await crypto.subtle.digest(
  'SHA-256', new TextEncoder().encode(v))))).replaceAll('+','-').replaceAll('/','_').replace(/=+$/,'')
export default {
  async scheduled(_event,{PILOT,AI_DB:db}) {
    const claim=await db.prepare("UPDATE ai_pilot_qa SET state='running' WHERE id=1 AND state='ready' RETURNING id").first()
    if(!claim) return
    const id=crypto.randomUUID(), checks=[]
    let checkpoint='guard', state='failed'
    const expect=(ok,name)=>{checkpoint=name;if(!ok)throw new Error(name);checks.push(name)}
    const post=(path,payload,token)=>PILOT.fetch(api+path,{method:'POST',redirect:'manual',
      headers:{'Content-Type':'application/json',...(token?{Authorization:'Bearer '+token}:{})},body:JSON.stringify(payload)})
    const read=(path,token)=>PILOT.fetch(data+path,{redirect:'manual',headers:{'X-Iumrah-Client':release,
        ...(token?{'X-Iumrah-Pilot':'Bearer '+token}:{})}})
    const statusOf=async pending=>{
      const r=await pending
      await r.body?.cancel()
      return r.status
    }
    try {
      const config=await db.prepare('SELECT enabled,sealed FROM owner_config WHERE id=1').first()
      expect(config?.enabled===0 && config.sealed===null,'provider-disconnected')
      expect((await statusOf(PILOT.fetch(admin+'/',{redirect:'manual'})))===403,'owner-forbidden')
      expect((await statusOf(read('?city=Makkah')))===401,'unpaired-forbidden')
      checkpoint='setup'
      const code=Array.from(crypto.getRandomValues(new Uint8Array(12)),b=>alnum[b%32]).join('')
      await db.prepare('INSERT INTO ai_devices(id,code_hash,expires) VALUES(?,?,unixepoch()+60)').bind(id,await sha(code)).run()
      const pair=await post('/v1/pair',{code})
      const {token}=await pair.json()
      expect(pair.ok&&typeof token==='string'&&token.length===43,'paired')
      expect((await statusOf(post('/v1/pair',{code})))===401,'replay-forbidden')
      const status=await post('/v1/session',{},token)
      expect(status.ok&&(await status.json()).modelReady===false,'model-off')
      checkpoint='hotels'
      const answer=await post('/v1/turn',{v:1,runId:crypto.randomUUID(),mode:'hotels',locale:'ru',city:'Makkah'},token)
      const events=(await answer.text()).trim().split('\n').map(JSON.parse)
      expect(answer.ok&&events.map(e=>e.type).join(',')==='start,search,hotels,done','ndjson')
      const ids=events[2].hotels.map(h=>h.id).sort()
      expect(ids.join(',')==='pilot-safa,pilot-wadi','two-cards')
      const detail=await read('/pilot-wadi',token)
      expect(detail.ok&&detail.headers.get('x-iumrah-api')===release&&(await detail.text()).includes('Demo · Wadi'),'detail')
      const noor=await read('?city=Madinah',token)
      expect(noor.ok && (await noor.json()).hotels?.[0]?.id==='pilot-noor','madinah')
      expect((await statusOf(post('/v1/leave',{},token)))===200,'leave')
      expect((await statusOf(read('/pilot-wadi',token)))===401,'revoked')
      expect(!await db.prepare('SELECT id FROM ai_runs WHERE device=?').bind(id).first(),'cascade')
      checkpoint='done'
      state='pass'
    } catch { /* Store only fixed labels. Never persist request or error bodies. */ }
    finally {
      await db.batch([
        db.prepare('DELETE FROM ai_devices WHERE id=?').bind(id),
        db.prepare('UPDATE ai_pilot_qa SET state=?,step=?,checks=?,finished=unixepoch() WHERE id=1')
          .bind(state,checkpoint,JSON.stringify(checks))
      ])
    }
  }
}
