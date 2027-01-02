// Local workerd only. The entry module below is not part of the worker bundle.
const {Miniflare} = require('miniflare')
const {resolve} = require('node:path')
const {mkdtempSync,rmSync} = require('node:fs')
const {tmpdir} = require('node:os')
const assert = require('node:assert/strict')
require('./schema.cjs')
const root=resolve(__dirname,'..')
const worker=String.raw`
import {pilotDatabase} from './store.mjs'
export {PilotStore} from './store.mjs'
import {generationUsage,reserveGeneration,coolDown} from '../budget.mjs'
import {makeService} from '../service.mjs'
import {random,authorizeSession,isOwner,logout} from '../owner/auth.mjs'
const check=(ok,label)=>{if(!ok)throw Error(label)}
export default {async fetch(req,bindings){
  const db=pilotDatabase(bindings.STORE)
  const env={AI_DB:db,PILOT_DAILY_MODEL_CALLS:'2',PILOT_ORIGIN:'https://pilot.invalid',OWNER_ORIGIN:'https://owner.invalid',
    OWNER_AUTH:'chatgpt-v1',SIWC_CLIENT_ID:'local-only',SIWC_OWNER_EMAIL:'test@example.invalid',OWNER_SEAL_KEY:random()}
  const q=(sql,...args)=>db.prepare(sql).bind(...args)
  if(new URL(req.url).pathname==='/reopen'){
    check(await q('SELECT revision FROM owner_config').first('revision')===8,'owner revision on restart')
    check((await generationUsage(env)).used===2,'quota on restart')
    check((await q('SELECT * FROM owner_session').first()).session_hash===null,'logout on restart')
    return Response.json({ok:true})
  }
  check(await q('SELECT revision FROM owner_config').first('revision')===0,'init')
  const cookie=async()=> (await authorizeSession(env,'subject')).split(';')[0]
  const admin=key=>new Request(env.OWNER_ORIGIN,{headers:{cookie:key}})
  const old=await cookie(), current=await cookie()
  check(!await isOwner(admin(old),env) && await isOwner(admin(current),env),'owner session rotation')
  const [other]=await Promise.allSettled([authorizeSession(env,'other')])
  check(other.status==='rejected' && await isOwner(admin(current),env),'owner subject pinning')
  let rolledBack=false
  try {
    await db.batch([q('UPDATE owner_config SET revision=2'),
      q("INSERT INTO ai_runs(id,device,started,mode,state) VALUES('run','missing',unixepoch(),'chat','running')")])
  } catch { rolledBack=true }
  check(rolledBack && await q('SELECT revision FROM owner_config').first('revision')===0,'FK batch rollback')
  const write=await q("INSERT INTO owner_flow VALUES(?,?,?,?,unixepoch()+60)",'code','browser','sealed',0).run()
  check(write.success && write.meta.changes===1,'changes')
  const consume=()=>q('DELETE FROM owner_flow WHERE challenge=? AND browser=? RETURNING *','code','browser').first()
  const won=await Promise.all([consume(),consume()])
  check(won.filter(r=>r?.sealed==='sealed').length===1 && won.includes(null),'single use')

  const service=makeService({owner:{isOwner,getActiveProvider:async()=>null}})
  const post=(path,body={},token)=>service(new Request(new URL(path,path.startsWith('/owner')?env.OWNER_ORIGIN:env.PILOT_ORIGIN),{
    method:'POST',headers:{'Content-Type':'application/json',...(path.startsWith('/owner')?{Origin:env.OWNER_ORIGIN,Cookie:current}:{}),
      ...(token?{Authorization:'Bearer '+token}:{})},body:JSON.stringify(body)}),env,{})
  const {code}=await (await post('/owner/pair')).json()
  check(code,'pair code')
  const {token}=await (await post('/v1/pair',{code})).json()
  check(token && (await post('/v1/pair',{code})).status===401,'pair replay')
  check((await (await post('/v1/session',{},token)).json()).modelReady===false,'paired device')
  const id=await q('SELECT id FROM ai_devices').first('id')
  const operations=await db.batch([
    q("INSERT INTO ai_runs(id,device,started,mode,revision,state) VALUES('r',?,unixepoch(),'chat',?,'complete')",id,null),
    q("INSERT INTO ai_travel_drafts(run,device,draft_id,revision,context_hash,options,expires) VALUES('r',?,'d',1,?,'[]',unixepoch()+60)",id,'a'.repeat(43)),
    q("INSERT INTO ai_booking_operations(device,request_id,private_id,run,draft_id,revision,receipt_id,offer_id,locale,party_cents,unit_cents,state,created,expires) VALUES(?,'a','b','r','d',1,'c','e','ru',100,50,'preparing',unixepoch(),unixepoch()+60)",id),
    q("UPDATE OR IGNORE ai_booking_operations SET state='ready' WHERE device=? RETURNING *",id),
    q("INSERT OR IGNORE INTO ai_booking_audit SELECT device,request_id,state,unixepoch() FROM ai_booking_operations WHERE device=?",id)])
  check(operations[3].results[0].state==='ready' && operations[4].meta.changes===1,'booking transition')
  check((await q('SELECT * FROM ai_booking_audit').all()).results.length===1,'audit')
  check((await Promise.all(Array.from({length:7},()=>reserveGeneration(env)))).filter(Boolean).length===2,'ceiling')
  await coolDown(env,'120')
  check((await generationUsage(env)).retryAt>0 && !await reserveGeneration({...env,PILOT_DAILY_MODEL_CALLS:'8'}),'cooldown')
  check((await post('/v1/leave',{},token)).ok && (await post('/v1/session',{},token)).status===401,'revocation')
  check(!await q('SELECT * FROM ai_booking_audit').first() && !await q('SELECT * FROM ai_runs').first(),'cascade')
  check((await generationUsage(env)).used===2,'quota survives logout')
  await logout(admin(current),env)
  check(!await isOwner(admin(current),env) && (await post('/owner/pair')).status===403,'owner logout')
  await q('UPDATE owner_config SET revision=8').run()
  return Response.json({ok:true})
}}
`
async function run(persist,route){
  const mf=new Miniflare({
    compatibilityDate:'2026-07-29',modulesRoot:root,
    modules:[{type:'ESModule',path:resolve(__dirname,'local-entry.mjs'),contents:worker},
      ...['isolated/store','isolated/schema','budget','service','companion','io','owner/auth','responses',
          'travel/checkout','travel/intent','travel/drafts','travel/plan','travel/render','travel/copy']
          .map(file=>({type:'ESModule',path:resolve(root,file+'.mjs')}))],
    durableObjects:{STORE:{className:'PilotStore',useSQLite:true}},
    durableObjectsPersist:persist,
    outboundService:()=>{throw Error('external requests disabled')}
  })
  try {
    const result=await mf.dispatchFetch('https://pilot.invalid/'+route)
    const body=await result.text()
    assert.equal(result.status,200,body)
    assert.deepEqual(JSON.parse(body),{ok:true})
    console.log(route ? 'PASS SQLite cold restart retains owner state, revocation and usage' :
      'PASS local workerd SQLite: owner flow, pinned subject, session rotation, pairing, atomic rollback, booking audit, revocation, daily ceiling and cooldown')
  } finally {await mf.dispose()}
}
const persist=mkdtempSync(resolve(tmpdir(),'pilot-local-'))
run(persist,'').then(()=>run(persist,'reopen')).finally(()=>rmSync(persist,{recursive:true,force:true}))
  .catch(err=>{console.error(err);process.exitCode=1})
