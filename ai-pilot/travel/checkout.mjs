import {privateJSON} from '../io.mjs'
// A model cannot call these operations. They accept a reference to a completed
// selection and rehydrate it through the private catalogue at both decision points.
import {digest, now} from '../owner/auth.mjs'
import {PilotError} from '../responses.mjs'
import {parseContext, localDay} from './intent.mjs'
import {recalculate} from './plan.mjs'
import {fingerprint, current} from './drafts.mjs'

const sql=(env,stmt,...values)=>env.AI_DB.prepare(stmt).bind(...values)
const fail=(code='invalid',status=400)=>{throw new PilotError(code,status)}
const conflict=()=>fail('conflict',409)
const changed=()=>fail('changed',409)
const expired=()=>fail('expired',410)
const unavailable=()=>fail('unavailable',503)
const uuid=x=>typeof x==='string' && /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(x)
const booking=x=>typeof x==='string' && /^IUM-[0-9]{4}-[A-Z0-9]{7}$/.test(x)
const exact=(body,fields)=>{
  if(body.v!==1 || Object.keys(body).length!==fields.length+1 || !fields.every(k=>Object.hasOwn(body,k))) fail()
}
const lang=new Set(['ru','en','uz','uz-cyrl','tr','ar','ms','id'])
const offerFields=['draftId','revision','offerId','receiptId','requestId','locale','context']
const live=`EXISTS (SELECT 1 FROM ai_devices a WHERE a.id=ai_booking_operations.device
 AND a.expires>unixepoch() AND a.token_hash IS NOT NULL)`
const latest=`AND run=(SELECT d.run FROM ai_travel_drafts d JOIN ai_runs r ON r.id=d.run
 WHERE d.device=ai_booking_operations.device AND d.draft_id=ai_booking_operations.draft_id
 AND r.state='complete' ORDER BY d.revision DESC,d.rowid DESC LIMIT 1)
 AND NOT EXISTS (SELECT 1 FROM ai_runs r WHERE r.device=ai_booking_operations.device
 AND r.state='running' AND r.started>unixepoch()-65)`
const active=`SELECT * FROM ai_booking_operations WHERE device=? AND request_id=? AND ${live}`
const ref=r=>({v:1,sandbox:true,requestId:r.request_id,draftId:r.draft_id,revision:r.revision,
  offerId:r.offer_id,receiptId:r.receipt_id,quoteId:r.quote_id,expiresAt:r.expires,
  state:r.state,currency:'USD',totalCents:r.party_cents,perPersonCents:r.unit_cents})
const checkoutView=r=>({...ref(r),traveler:'Demo Pilgrim',contact:'pilgrim-'+r.private_id+'@example.invalid'})
const read=(env,d,id)=>sql(env,active,d,id).first()
const audit=(env,d,id)=>sql(env,`INSERT OR IGNORE INTO ai_booking_audit(device,request_id,stage,at)
 SELECT device,request_id,state,unixepoch() FROM ai_booking_operations WHERE device=? AND request_id=?`,d,id)

// The paired installation is the authority. Neither a customer identifier nor
// a profile hint from a model or the device can select another account.
export async function pilotSubject(device) {
  const data=new TextEncoder().encode('iumrah.pilot.checkout.v1/'+device)
  return Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',data)),b=>b.toString(16).padStart(2,'0')).join('')
}

async function transition(env,row,from,to,extra='',args=[],guard='') {
  const result=await env.AI_DB.batch([
    sql(env,`UPDATE OR IGNORE ai_booking_operations SET state=? ${extra}
     WHERE device=? AND request_id=? AND state=? AND ${live} ${guard} RETURNING *`,
     to,...args,row.device,row.request_id,from),
    audit(env,row.device,row.request_id)
  ])
  return result[0].results[0]
}

async function privateCall(env,op,payload,signal) {
  const url='https://kepler-internal.invalid/booking/v1/'+op
  let result
  try {
    result=await privateJSON(env.KEPLER,url,{method:'POST',redirect:'error',
      headers:{'content-type':'application/json','x-iumrah-service':'booking-1'},
      body:JSON.stringify(payload)},signal,op==='commit'?25000:10000,131072)
  } catch { unavailable() }
  const {ok,value}=result
  if(!ok || value?.ok!==true) {
    if(value?.error==='missing' && op==='recover') return null
    if(['expired','changed','conflict'].includes(value?.error)) fail(value.error,value.error==='expired'?410:409)
    unavailable()
  }
  return value
}

function checkTotal(row,response) {
  if(!uuid(response.quoteId) || (row.quote_id && response.quoteId!==row.quote_id) ||
      response.currency!=='USD' || response.totalCents!==row.party_cents ||
      response.perPersonCents!==row.unit_cents) changed()
}

async function project(env,row,data) {
  checkTotal(row,data)
  const {bookingID,booking:b,trip:t,observedAt,pilotExpiresAt}=data
  if(!booking(bookingID) || b?.id!==bookingID || t?.bookingID!==bookingID ||
      !Number.isSafeInteger(t.bookingNumber) || t.bookingNumber<1 || typeof t.tripID!=='string' || !t.tripID.startsWith('trip-') || !uuid(t.tripID.slice(5)) ||
      b.generatorTrace?.quoteId!==row.quote_id || !Number.isFinite(b.totalUsd) || !Number.isFinite(b.perPilgrimUsd) ||
      b.status!=='AVAILABILITY_CHECK' || t.status!=='availability_check' ||
      Math.round(b.totalUsd*100)!==row.party_cents || Math.round(b.perPilgrimUsd*100)!==row.unit_cents ||
      !Number.isSafeInteger(pilotExpiresAt) || pilotExpiresAt>now()+3605 ||
      typeof observedAt!=='string'|| !Number.isFinite(Date.parse(observedAt)) ||
      Math.abs(now()-Date.parse(observedAt)/1000)>60 || pilotExpiresAt>Date.parse(observedAt)/1000+3600 ||
      (row.booking_id && row.booking_id!==bookingID)) unavailable()
  if(pilotExpiresAt<=now()) expired()
  if(row.state==='committing') {
    row=await transition(env,row,'committing','booked',',booking_id=?,finished=unixepoch()',[bookingID])
      ?? await read(env,row.device,row.request_id)
  }
  if(row?.state!=='booked' || row.booking_id!==bookingID) conflict()
  if(!await read(env,row.device,row.request_id)) fail('unpaired',401)
  // Never forward the private booking proof or any private service headers.
  return {...ref(row),bookingID,booking:b,trip:t,observedAt,pilotExpiresAt}
}

async function recover(env,row,signal) {
  const payload={v:1,subject:await pilotSubject(row.device),requestId:row.private_id}
  const data=await privateCall(env,'recover',payload,signal)
  return data ? project(env,row,data) : null
}

async function validated(env,device,body,signal,deps) {
  const {draftId,revision,offerId,receiptId,requestId,locale,context}=body
  if(![draftId,offerId,receiptId,requestId].every(uuid) || !lang.has(locale) ||
     typeof context!=='string' || !context.length || context.length>2048) fail()
  let q
  try { q=parseContext(context) } catch { fail() }
  if(!q || q.draftId!==draftId || q.revision!==revision) fail()
  const d=await sql(env,current,device,draftId).first()
  if(!d || d.revision!==revision || d.selected_offer!==offerId || d.receipt_id!==receiptId ||
     d.context_hash!==await digest(context)) conflict()
  if(d.expires<=now() || q.start<=localDay(Date.now())) expired()
  const option=JSON.parse(d.options).find(o=>o.id===offerId)
  if(!option) conflict()
  signal.throwIfAborted()
  const result=await recalculate({...deps,env,signal,turn:{travel:{render:1}}},q)
  if(result.reason==='stale') expired()
  if(['unavailable','partial'].includes(result.reason)) unavailable()
  if(!result.offers?.length) changed()
  if(!result.rich) unavailable()
  for(const [i,offer] of result.offers.entries()){
    const item=result.rich.items[i]
    if(await fingerprint(offer,item)!==option.hash) continue
    if(offer.expiresAt<option.expires || offer.totalCents!==option.total) changed()
    signal.throwIfAborted()
    return {run:d.run,expires:d.expires,offer:{...offer,id:offerId,expiresAt:option.expires},
      item:{...item,id:offerId},input:result.choice[i].input}
  }
  changed()
}

async function reserve(env,d,b,snapshot) {
  const id=crypto.randomUUID()
  const result=await env.AI_DB.batch([
    sql(env,`INSERT OR IGNORE INTO ai_booking_operations
      (device,request_id,private_id,run,draft_id,revision,receipt_id,offer_id,locale,party_cents,unit_cents,state,created,expires)
     SELECT id,?,?,?,?,?,?,?,?,?,?,'preparing',unixepoch(),min(expires,?,unixepoch()+300)
       FROM ai_devices WHERE id=? AND token_hash IS NOT NULL AND expires>unixepoch()
       AND NOT EXISTS (SELECT 1 FROM ai_booking_operations WHERE device=? AND draft_id=? AND state IN ('committing','booked'))
       AND (SELECT count(*) FROM ai_booking_operations WHERE device=? AND state IN ('committing','booked'))<8`,
       b.requestId,id,snapshot.run,b.draftId,b.revision,b.receiptId,b.offerId,b.locale,snapshot.offer.totalCents,
       snapshot.offer.perPersonCents,snapshot.expires,d,d,b.draftId,d),
    audit(env,d,b.requestId),sql(env,active,d,b.requestId)
  ])
  const row=result[2].results[0]
  if(!row || row.run!==snapshot.run || row.receipt_id!==b.receiptId || !lang.has(b.locale)) conflict()
  return row
}

function consistent(row,body) {
  return row && row.draft_id===body.draftId && row.revision===body.revision && row.offer_id===body.offerId &&
    row.receipt_id===body.receiptId && lang.has(body.locale) && row.request_id===body.requestId
}

export async function bookingOperation(op,env,device,body,request,deps) {
  if(env.PILOT_BOOKING_MODE!=='sandbox-v1' || !env.KEPLER) fail('disabled',503)
  const signal=request.signal
  const d=device.id
  if(op==='list'){
    exact(body,[])
    const query=await sql(env,`SELECT * FROM ai_booking_operations WHERE device=? AND ${live}
      AND state IN ('committing','booked') AND confirmed>unixepoch()-3600 ORDER BY confirmed DESC LIMIT 8`,d).all()
    const records=[]
    for(const row of query.results){
      try {
        const record=await recover(env,row,signal)
        if(record) records.push(record)
        else if(row.state==='booked') unavailable()
      } catch (error) { if(error.code!=='expired') throw error }
    }
    return {v:1,sandbox:true,records}
  }
  if(op==='status') {
    const byID=Object.hasOwn(body,'bookingID')
    exact(body,[byID?'bookingID':'requestId'])
    if(byID ? !booking(body.bookingID) : !uuid(body.requestId)) fail()
    const row=byID ? await sql(env,`SELECT * FROM ai_booking_operations WHERE device=? AND booking_id=? AND ${live}`,d,body.bookingID).first()
      :await read(env,d,body.requestId)
    if(!row) fail('missing',404)
    if(row.state==='committing'||row.state==='booked') {
      const record=await recover(env,row,signal)
      if(record) return record
      if(row.state==='booked') unavailable()
    }
    if(row.expires<=now()) expired()
    if(row.state==='ready' || (row.state==='committing' && row.confirmed<=now()-30)) return checkoutView(row)
    return ref(row)
  }
  if(op==='cancel'){
    exact(body,['requestId','quoteId'])
    if(!uuid(body.requestId)||!uuid(body.quoteId)) fail()
    const row=await read(env,d,body.requestId)
    if(!row || row.quote_id!==body.quoteId) conflict()
    const cancelled=await transition(env,row,'ready','cancelled',',finished=unixepoch()') ?? await read(env,d,body.requestId)
    if(cancelled?.state!=='cancelled') conflict()
    return ref(cancelled)
  }
  const commit=op==='commit'
  if(!commit && op!=='prepare') fail()
  exact(body,commit?[...offerFields,'quoteId','confirmed']:offerFields)
  if(!uuid(body.requestId) || (commit && (body.confirmed!==true || !uuid(body.quoteId)))) fail()
  let row=await read(env,d,body.requestId)
  if(row && !consistent(row,body)) conflict()
  if(commit && (!row || row.quote_id!==body.quoteId)) conflict()
  if(row && ['booked','committing'].includes(row.state)){
    const found=await recover(env,row,signal)
    if(found) return found
    if(row.state==='booked') unavailable()
    if(!commit || row.confirmed>now()-30) fail('pending',409)
  }
  if(row && ['cancelled','invalid'].includes(row.state)) conflict()
  if(row && row.expires<=now()) expired()
  let snapshot
  try {snapshot=await validated(env,d,body,signal,deps)}
  catch(error){
    if(row?.state==='ready' && ['expired','changed','conflict'].includes(error.code))
      await transition(env,row,'ready','invalid',',finished=unixepoch()')
    throw error
  }
  if(!row) row=await reserve(env,d,body,snapshot)
  if(row.run!==snapshot.run || !consistent(row,body)) conflict()
  const payload={v:1,requestId:row.private_id,subject:await pilotSubject(d),locale:row.locale,
    expiresAt:row.expires,offer:snapshot.offer,item:snapshot.item,input:snapshot.input}
  if(!commit) {
    if(row.state==='ready') return checkoutView(row)
    if(row.state!=='preparing') conflict()
    const data=await privateCall(env,'prepare',payload,signal)
    checkTotal(row,data)
    if(data.expiresAt!==row.expires || row.expires<=now()) expired()
    row=await transition(env,row,'preparing','ready',',quote_id=?',[data.quoteId],latest+' AND expires>unixepoch()')
      ?? await read(env,d,row.request_id)
    if(row?.state!=='ready'||row.quote_id!==data.quoteId) conflict()
    return checkoutView(row)
  }
  if(row.state!=='ready' && row.state!=='committing') conflict()
  signal.throwIfAborted()
  // A retry after a lost response may reacquire the lease only when
  // recovery found nothing and the original service deadline has passed.
  const guard=row.state==='ready'
    ? latest+` AND expires>unixepoch() AND (SELECT count(*) FROM ai_booking_operations x WHERE
       x.device=ai_booking_operations.device AND x.state IN ('booked','committing'))<8`
    : latest+' AND expires>unixepoch() AND confirmed<=unixepoch()-30'
  const owner=await transition(env,row,row.state,'committing',',confirmed=unixepoch()',[],guard)
  if(!owner){
    const current=await read(env,d,row.request_id)
    if(current?.state==='booked') return (await recover(env,current,signal)) ?? unavailable()
    if(current?.state==='committing') fail('pending',409)
    conflict()
  }
  row=owner
  payload.quoteId=row.quote_id
  payload.confirmed=true
  // Confirmation is durable. A lost response is reconciled by status/recover.
  // Repeating the call always presents the same private request and quote.
  const data=await privateCall(env,'commit',payload,AbortSignal.timeout(25000))
  return project(env,row,data)
}
