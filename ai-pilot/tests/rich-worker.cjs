// Invoked by travel-worker.cjs in local workerd. No billing, provider, booking or network.
'use strict'
const assert=require('node:assert/strict')
const {randomUUID,randomBytes,createHash}=require('node:crypto')

module.exports=async function({db,hotelDB,turn,trip,post,context,token}){
  assert.equal(trip.rich?.v,1)
  assert.equal(trip.rich?.revision,context.revision)
  assert.equal(trip.rich?.draftId,context.draftId)
  assert.equal(trip.rich.items.length,2)
  assert.doesNotMatch(JSON.stringify(trip.rich),/\b(price_basis|internal|supplierCostUsd|nightly|amountUsd|journeyFare|percentage|markup|fare|margin|https?)\b/)
  for(const [i,item] of trip.rich.items.entries()){
    assert.equal(item.id,trip.offers[i].id)
    assert.deepEqual(item.legs.map(l=>l.id),['pilot-pair-out','pilot-pair-in'])
    assert.deepEqual(item.legs.map(l=>l.arr-l.dep),[19800,17100])
    assert.equal(item.legs[0].carrier,'Demo Air')
    assert.equal(item.legs[0].baggage,'20 kg')
    assert.equal(item.legs[1].baggage,undefined)
    assert.deepEqual(item.stays.map(h=>h.city),['Makkah','Madinah'])
    assert.equal(item.stays[0].room,'Demo · Triple')
    assert.equal(item.stays[1].capacity,3)
    assert.equal(item.stays[1].photo,undefined)
    assert.equal(item.lines.reduce((sum,line)=>sum+line.cents,0),trip.offers[i].totalCents)
    assert.equal(item.lines.find(x=>x.kind==='haramain_train_addon').cents,45000)
    assert.ok(item.lines.some(l=>l.kind==='rounding'&&l.cents<0))
  }
  const draft={v:1,draftId:context.draftId,revision:trip.revision,offerId:trip.offers[0].id,
    context:trip.context,requestId:randomUUID()}
  const select=(data,auth=token)=>post('travel/select',data,auth)
  const accepted=async data=>{
    const res=await select(data)
    const result=await res.json()
    assert.equal(res.status,200,JSON.stringify(result))
    return result
  }
  const reject=async(data,status,reason,auth)=>{
    const res=await select(data,auth)
    const result=await res.json()
    assert.equal(res.status,status,JSON.stringify(result))
    assert.deepEqual(result,{error:reason})
  }
  await reject({...draft,totalCents:1},400,'invalid')
  await reject({...draft,offerId:randomUUID()},409,'conflict')
  await reject({...draft,context:JSON.stringify({...context,adults:6})},409,'conflict')
  await reject({...draft,revision:2},400,'invalid')
  await reject({...draft,requestId:'not-an-id'},400,'invalid')
  await reject(draft,401,'unpaired','x'.repeat(43))
  const other=randomBytes(32).toString('base64url'),otherID=randomUUID()
  await db.prepare('INSERT INTO ai_devices(id,token_hash,expires) VALUES(?,?,unixepoch()+120)')
    .bind(otherID,createHash('sha256').update(other).digest('base64url')).run()
  await reject(draft,409,'conflict',other)
  await db.prepare('DELETE FROM ai_devices WHERE id=?').bind(otherID).run()

  const id=trip.rich.items[0].stays[0].id
  const priceChange=delta=>hotelDB.prepare('UPDATE hotel_price_cache SET nightly_price_usd=nightly_price_usd+? WHERE hotel_id=?').bind(delta,id).run()
  await hotelDB.prepare("UPDATE hotel_price_cache SET status='stale' WHERE hotel_id='pilot-noor'").run()
  await reject(draft,410,'expired')
  await hotelDB.prepare("UPDATE hotel_price_cache SET status='fresh' WHERE hotel_id='pilot-noor'").run()
  await priceChange(30)
  await reject(draft,409,'changed')
  await priceChange(-30)
  assert.equal((await db.prepare('SELECT count(*) AS n FROM ai_travel_drafts WHERE receipt_id IS NOT NULL').first()).n,0)
  console.log('PASS rich v1, legacy fallback, private amounts absent, signed rounding, device/context/price revalidation')

  const [a,b]=await Promise.all([accepted(draft),accepted(draft)])
  assert.deepEqual(a,b)
  assert.deepEqual(a,{v:1,draftId:draft.draftId,revision:draft.revision,offerId:draft.offerId,requestId:draft.requestId,
    receiptId:b.receiptId,totalCents:trip.offers[0].totalCents,expiresAt:trip.offers[0].expiresAt})
  assert.match(a.receiptId,/^[a-f0-9-]{36}$/)
  const key=randomUUID()
  assert.deepEqual(await accepted({...draft,requestId:key}),{...a,requestId:key})
  await reject({...draft,offerId:trip.offers[1].id,requestId:randomUUID()},409,'conflict')
  const row=await db.prepare('SELECT * FROM ai_travel_drafts WHERE receipt_id=?').bind(a.receiptId).first()
  assert.equal(row.selected_offer,draft.offerId)
  assert.ok(!JSON.stringify(row).includes(context.start) && !JSON.stringify(row).includes('Demo'))
  console.log('PASS concurrent identical taps, lost acknowledgement, new request ID, incompatible second pick, one receipt')
  const update={...turn,runId:randomUUID(),travel:{...turn.travel,context:trip.context,query:{...turn.travel.query,train:false}}}
  const second=await post('turn',update,token)
  const entries=(await second.text()).trim().split('\n').map(JSON.parse)
  const changed=entries.find(e=>e.type==='travel')?.travel
  assert.equal(entries.at(-1).type,'done')
  assert.equal(changed.rich.revision,draft.revision+1)
  assert.equal(changed.rich.draftId,context.draftId)
  assert.equal(changed.offers[0].totalCents,a.totalCents-45000)
  await reject(draft,409,'conflict')
  const retry=await post('turn',{...update,runId:randomUUID()},token)
  const forked=(await retry.text()).trim().split('\n').map(JSON.parse).find(e=>e.type==='travel')?.travel
  assert.equal(forked?.forkedFromRevision,context.revision)
  assert.equal(forked.revision,1)
  assert.notEqual(forked.rich.draftId,context.draftId)
  assert.equal(forked.rich.revision,1)
  assert.deepEqual(JSON.parse(forked.context),{...JSON.parse(changed.context),draftId:forked.rich.draftId,revision:1})
  assert.equal(forked.offers[0].totalCents,changed.offers[0].totalCents)
  const forged={...update,runId:randomUUID(),travel:{...update.travel,context:JSON.stringify({...context,adults:2})}}
  const bad=await post('turn',forged,token)
  const denied=(await bad.text()).trim().split('\n').map(JSON.parse)
  assert.equal(denied.at(-1).type,'error')
  assert.equal(denied.at(-1).code,'conflict')
  assert.ok(!denied.some(e=>e.travel))
  console.log('PASS verified retry forks historical context, tampered historical context cannot fork')
  const latest={...draft,revision:changed.revision,context:changed.context,offerId:changed.offers[0].id}
  await reject(latest,409,'conflict') // idempotency key belongs to the original selection
  await db.prepare('UPDATE ai_travel_drafts SET expires=unixepoch()-1 WHERE run=?').bind(update.runId).run()
  await reject({...latest,requestId:randomUUID()},410,'expired')
  console.log('PASS revision supersession, new train total, idempotency key collision, expired option')
  const branch={...draft,requestId:randomUUID(),revision:forked.revision,draftId:forked.rich.draftId,
    context:forked.context,offerId:forked.offers[0].id}
  const alternate={...branch,requestId:randomUUID(),offerId:forked.offers[1].id}
  const contenders=await Promise.all([select(branch),select(alternate)])
  assert.deepEqual(contenders.map(x=>x.status).sort(),[200,409])
  const picked=await contenders.find(x=>x.ok).json()
  const loser=await contenders.find(x=>!x.ok).json()
  assert.equal(loser.error,'conflict')
  assert.ok(forked.offers.some(o=>o.id===picked.offerId && o.totalCents===picked.totalCents))
  assert.equal((await db.prepare('SELECT count(*) AS n FROM ai_travel_drafts WHERE draft_id=? AND selected_offer IS NOT NULL').bind(branch.draftId).first()).n,1)
  console.log('PASS simultaneous competing options yield a single confirmed draft selection')
  return a
}
