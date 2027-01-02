// Every display value is projected from an eligible pair of inventory records.
// Model text and tool presentation hints cannot supply prices, URLs or actions.
const safeID = v => typeof v==='string' && /^[A-Za-z0-9_-][A-Za-z0-9_.~-]{0,159}$/.test(v) && !v.includes('..')
const label = (s,n) => typeof s==='string' && s.length>0 && s.length<=n && s.trim()===s &&
  !/[\p{C}<>\u2028\u2029]/u.test(s)
const kinds=new Set(['flight_roundtrip','makkah_hotel','madinah_hotel','visa','meals',
  'transfers','vip_transfer_upgrade','haramain_train_addon','accompaniment','ziyarat_makkah','ziyarat_madinah',
  'support','payment','rounding'])

function projection(input,total,priceBreakdown) {
  try {
    const rows=priceBreakdown(input)
    if (!Array.isArray(rows) || !rows.length || rows.length>16) return []
    let sum=0
    const result=[],used=new Set()
    for(const {kind,cents} of rows) {
      if(!kinds.has(kind) || used.has(kind) || !Number.isSafeInteger(cents) ||
        Math.abs(cents)>1e12 || (kind!=='rounding' && cents<0)) return []
      used.add(kind)
      result.push({kind,cents})
      sum+=cents
    }
    if(!used.has('flight_roundtrip') || !used.has('makkah_hotel') ||
        used.has('madinah_hotel')!==input.includeMadinah ||
        used.has('haramain_train_addon')!==input.includeHaramainTrain) return []
    return sum===total?result:[]
  } catch { return [] }
}

function segment(id,direction,leg) {
  if(!safeID(id) || !Number.isSafeInteger(leg.dep) || !Number.isSafeInteger(leg.arr) ||
     leg.dep>=leg.arr || leg.arr-leg.dep>48*3600) throw Error('segment')
  const {dep,arr,stops,carrier,baggage}=leg
  return {id:id+'-'+direction,dep,arr,stops,
    ...(label(carrier,80)?{carrier}:{}),...(label(baggage,120)?{baggage}:{})}
}

function stay(record){
  const {id,city,stars,capacity,room,imageId}=record
  if(!safeID(id) || id==='client' || id==='team' || capacity>12) throw Error('stay')
  // The API returns a relative path. Neither source URLs nor storage keys cross the gateway.
  // No walking distances are inferred from coordinates or marketing copy.
  return {id,city,stars,capacity,
    ...(safeID(imageId)?{photo:'/api/catalog/hotels/'+id+'/images/'+imageId}:{}),
    ...(label(room,96)?{room}:{})}
}

export function renderTrip(q,choice,priceBreakdown) {
  try {
    const items=choice.map(({f,a,b,input,offer})=>{
      const lines=projection(input,offer.totalCents,priceBreakdown)
      return {id:offer.id,
        legs:[segment(f.outID,'out',f.out),segment(f.homeID,'in',f.home)],
        stays:b?[stay(a),stay(b)]:[stay(a)], lines,
        ...(!lines.length?{linesUnavailable:true}:{})}
    })
    return {v:1,draftId:q.draftId,revision:q.revision,items}
  } catch { return null } // Ordinary 03 text and offers still work without a card.
}
