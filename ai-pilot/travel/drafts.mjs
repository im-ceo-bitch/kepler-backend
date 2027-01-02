// Server-scoped, short-lived draft selections. No booking API or model call.
import {digest,now} from '../owner/auth.mjs'
import {parseContext,localDay} from './intent.mjs'
import {recalculate} from './plan.mjs'
import {PilotError} from '../responses.mjs'

const sql=(env,s,...args)=>env.AI_DB.prepare(s).bind(...args)
const fail=(code,status)=>{throw new PilotError(code,status)}
const uuid=v=>typeof v==='string' && /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(v)
const conflict=()=>fail('conflict',409)
const invalid=()=>fail('invalid',400)
const unavailable=()=>fail('unavailable',503)
const expired=()=>fail('expired',410)
const missingSchema=e=>/no such table: (?:main\.)?ai_travel_drafts\b/i.test(e?.message)

// Ignore the transient offer ID and rolling 15-minute horizon during recheck.
// Database IDs, timetable, options and every public cent must still match.
export async function fingerprint(offer,item) {
  const {id,expiresAt,...summary}=offer
  const {id:optionId,...details}=item
  if(id!==optionId) throw Error('draft binding')
  return digest(JSON.stringify([summary,details]))
}
export const current=`SELECT d.* FROM ai_travel_drafts d JOIN ai_runs r ON r.id=d.run AND r.device=d.device
  JOIN ai_devices a ON a.id=d.device
  WHERE d.device=? AND d.draft_id=? AND r.state='complete' AND a.expires>unixepoch()
  ORDER BY d.revision DESC,d.rowid DESC LIMIT 1`

export async function remember(env,device,turn,travel) {
  // The previous schema remains usable during rolling upgrades.
  const q=parseContext(travel.context)
  const options=[]
  if(travel.rich) {
    for(const [i,offer] of travel.offers.entries()) {
      const item=travel.rich.items[i]
      options.push({id:offer.id,hash:await fingerprint(offer,item),total:offer.totalCents,expires:offer.expiresAt,
        legs:item.legs.map(l=>l.id),stays:item.stays.map(h=>h.id)})
    }
  }
  try {
    const previous=await sql(env,current,device,q.draftId).first()
    if(previous) {
      const prior=q.revision-1
      if(!turn.travel.context || previous.revision<prior) conflict()
      const oldHash=await digest(turn.travel.context)
      if(previous.revision===prior){
        if(previous.context_hash!==oldHash) conflict()
      } else {
        // A regenerated answer or lost response may race a completed update.
        // Fork a verified historical branch instead of overwriting the newer draft.
        const historical=await sql(env,`SELECT 1 FROM ai_travel_drafts d JOIN ai_runs r
          ON r.id=d.run AND r.device=d.device WHERE d.device=? AND d.draft_id=?
          AND d.revision=? AND d.context_hash=? AND r.state='complete' LIMIT 1`,
          device,q.draftId,prior,oldHash).first()
        if(!historical) conflict()
        q.draftId=crypto.randomUUID()
        q.revision=1
        Object.assign(travel,{forkedFromRevision:prior,revision:q.revision,context:JSON.stringify(q)})
        if(travel.rich) Object.assign(travel.rich,{draftId:q.draftId,revision:q.revision})
      }
    }
    const hash=await digest(travel.context)
    const stored=await sql(env,`INSERT INTO ai_travel_drafts(run,device,draft_id,revision,context_hash,options,expires)
      SELECT r.id,d.id,?,?,?,?,? FROM ai_devices d JOIN ai_runs r ON d.id=r.device
      WHERE d.id=? AND r.id=? AND d.expires>unixepoch() AND r.state='running' RETURNING run`,
      q.draftId,q.revision,hash,JSON.stringify(options),travel.expiresAt||0,device,turn.runId).first()
    if(!stored) throw new PilotError('cancelled')
  } catch(e) {
    if(!missingSchema(e)) throw e
    delete travel.rich
  }
}

function validate(body) {
  if(!body||body.v!==1 || Object.keys(body).length!==6 || ![body.requestId,body.draftId,body.offerId].every(uuid) ||
      typeof body.context!=='string') invalid()
  let q
  try{ q=parseContext(body.context) }catch{invalid()}
  if(q.draftId!==body.draftId || q.revision!==body.revision) invalid()
  return q
}

export async function selectDraft(env,device,body,request,deps) {
  const q=validate(body)
  const {offerId,revision,requestId,draftId}=body
  const hash=await digest(body.context)
  const lookup=async()=>{
    const row=await sql(env,current,device,draftId).first()
    if(!row || row.revision!==revision || row.context_hash!==hash) conflict()
    const option=JSON.parse(row.options).find(x=>x.id===offerId)
    if(!option) conflict()
    if(row.expires<=now() || q.start<=localDay(Date.now())) expired()
    if(row.selected_offer && row.selected_offer!==offerId) conflict()
    return {row,option}
  }
  const receipt=({row,option})=>({v:1,draftId,revision,offerId,requestId,receiptId:row.receipt_id,
    totalCents:option.total,expiresAt:option.expires})

  const initial=await lookup()
  const {row,option}=initial
  const used=await sql(env,'SELECT run FROM ai_travel_drafts WHERE device=? AND request_id=?',device,requestId).first()
  if(used && used.run!==row.run) conflict()
  if(row.selected_offer) return receipt(initial)

  // Independent, bounded reread. Repricing never broadens the scope of the candidate list.
  const abort=new AbortController()
  const disconnect=()=>abort.abort()
  const timer=setTimeout(disconnect,10000)
  request.signal.addEventListener('abort',disconnect,{once:true})
  try {
    if(request.signal.aborted) disconnect()
    abort.signal.throwIfAborted()
    const result=await recalculate({...deps,env,signal:abort.signal,turn:{travel:{render:1}}},q)
    if(result.reason==='stale') expired()
    if(['unavailable','partial'].includes(result.reason)) unavailable()
    if(!result.offers?.length) fail('changed',409)
    if(!result.rich) unavailable()
    let matched=false
    for(const [i,fresh] of result.offers.entries()) {
      if(await fingerprint(fresh,result.rich.items[i])!==option.hash) continue
      if(fresh.expiresAt<option.expires) fail('changed',409)
      matched=true
      break
    }
    if(!matched) fail('changed',409)
    if(q.start<=localDay(Date.now())) expired()
    abort.signal.throwIfAborted()
    // The last check and the write are one conditional D1 statement. A second
    // contender either observes the winning receipt or gets a conflict.
    const stored=await sql(env,`UPDATE OR IGNORE ai_travel_drafts
      SET request_id=?,receipt_id=?,selected_offer=?,selected_at=unixepoch()
      WHERE run=? AND device=? AND selected_offer IS NULL AND expires>unixepoch()
      AND EXISTS(SELECT 1 FROM ai_devices WHERE id=? AND expires>unixepoch() AND token_hash IS NOT NULL)
      AND NOT EXISTS(SELECT 1 FROM ai_runs WHERE device=? AND state='running' AND started>unixepoch()-65)
      AND run=(SELECT d.run FROM ai_travel_drafts d JOIN ai_runs r ON r.id=d.run AND r.device=d.device
        WHERE d.device=? AND d.draft_id=? AND r.state='complete'
        ORDER BY d.revision DESC,d.rowid DESC LIMIT 1)
      RETURNING *`,requestId,crypto.randomUUID(),offerId,row.run,device,device,device,device,draftId).first()
    if(stored) return receipt({row:stored,option})
    const refreshed=await lookup()
    if(!refreshed.row.selected_offer) conflict()
    return receipt(refreshed)
  } finally {
    clearTimeout(timer)
    request.signal.removeEventListener('abort',disconnect)
  }
}
