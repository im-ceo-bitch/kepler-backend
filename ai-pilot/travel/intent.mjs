// Travel context is a description of constraints, never a capability or a quote.
export const airports = ['TAS','SKD','BHK','UGC','NMA','FEG','NCU','TMJ','KSQ','AZN','NAV']
const routes=['makkah','makkahFirst','madinahFirst']
const range=(min,max)=>({type:'integer',minimum:min,maximum:max})
const choice=values=>({type:'string',enum:values})
const date={type:'string',pattern:'^20[0-9]{2}-[0-9]{2}-[0-9]{2}$'}
const bool={type:'boolean'}
const fields={
  origin:choice(airports),start:date,end:date,adults:range(1,9),children:range(0,8),infants:range(0,8),
  needsAccessibleRoom:bool,rooms:range(1,9),route:choice(routes),medinaNights:range(0,29),direct:bool,train:bool,
  budgetUsd:range(1,1000000),budgetScope:choice(['group','person']),durationDays:range(2,31),
  amenity:choice(['wifi','parking','shuttle']),hotelName:{type:'string',maxLength:64},minStars:range(1,5),maxWalkMeters:range(1,20000)
}
const changes={
  ...fields,reset:bool,shiftStartDays:range(-30,30),shiftEndDays:range(-30,30),
  clearBudget:bool,clearHotel:bool
}
const properties=Object.fromEntries(Object.entries(changes).map(([k,v])=>[k,{anyOf:[v,{type:'null'}]}]))
export const plannerTool={
  type:'function',name:'plan_trip',strict:true,
  description:'Search Kepler for a read-only Umrah trip draft or update the current constraints. Use even when details are missing. Send only explicitly given changes. Set every other field to null. Dates are local departure days, durationDays includes both days. Never invent a date, passenger count, rooms or city order. Makkah via JED, Madinah via MED. train requests a Haramain estimate. amenity is a required published hotel service in each city. Do not claim it is free. budgetUsd is USD only, budgetScope group or person. Shift the two dates independently. reset=true only for a new trip.',
  parameters:{type:'object',additionalProperties:false,required:Object.keys(properties),properties}
}
const obj=value=>value!==null&&typeof value==='object'&&!Array.isArray(value)
export const localDay=now=>new Date(now+5*3600000).toISOString().slice(0,10)
export const nights=(a,b)=>(Date.parse(b)-Date.parse(a))/86400000
export const shift=(date,delta)=>new Date(Date.parse(date)+delta*86400000).toISOString().slice(0,10)
function check(value,schema) {
  if(!schema||!Object.hasOwn(schema,'type')) return false
  if(schema===date) return typeof value==='string' && /^20\d\d-\d\d-\d\d$/.test(value) &&
    Number.isFinite(Date.parse(value)) && shift(value,0)===value
  if(schema.enum) return schema.enum.includes(value)
  if(schema.type==='integer') return Number.isSafeInteger(value)&&value>=schema.minimum&&value<=schema.maximum
  if(schema.type==='boolean') return typeof value==='boolean'
  return typeof value==='string'&&value.trim().length>0&&value.length<=schema.maxLength&&
    /^[\p{L}\p{M}\p{N} &’'·.-]+$/u.test(value)
}
function pick(o,schema) {
  if(!obj(o)) throw new Error('travel fields')
  const result={}
  for(const [key,value] of Object.entries(o)){
    if(!Object.hasOwn(schema,key)||!check(value,schema[key])) throw new Error('travel value')
    result[key]=value
  }
  return result
}
export function parseTool(item){
  if(typeof item.arguments!=='string'||item.arguments.length>4096||!/^[-a-zA-Z0-9_.]{1,256}$/.test(item.call_id||'')) throw new Error('tool')
  const o=JSON.parse(item.arguments)
  if(!obj(o)||Object.keys(o).length!==Object.keys(changes).length||Object.keys(changes).some(k=>!Object.hasOwn(o,k)))
    throw new Error('incomplete tool')
  return pick(Object.fromEntries(Object.entries(o).filter(([,v])=>v!==null)),changes)
}
export function parseContext(text) {
  if(text===undefined) return null
  if(typeof text!=='string'||new TextEncoder().encode(text).length>2048) throw new Error('context')
  const {revision,draftId,...rest}=JSON.parse(text)
  if(!Number.isInteger(revision)||revision<1||revision>1000000||typeof draftId!=='string'||
     !/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(draftId))
    throw new Error('version')
  return {revision,draftId,...pick(rest,fields)}
}
export function modelContext(context){
  if(!context) return {}
  const {revision,draftId,...criteria}=context
  return criteria
}
export function draft(context,delta,manual,now){
  const patch=pick(delta,manual?fields:changes)
  const prev=patch.reset ? null:context
  const q=manual||!prev ? {} : {...prev}
  q.draftId=prev?.draftId??crypto.randomUUID()
  q.revision=(prev?.revision??0)+1
  if(q.revision>1000000)throw new Error("revision limit")
  if(patch.clearBudget){delete q.budgetUsd;delete q.budgetScope}
  if(patch.clearHotel){for(const k of ['minStars','hotelName','amenity','maxWalkMeters','needsAccessibleRoom'])delete q[k]}
  if(patch.route==='makkah'){q.medinaNights=0;q.train=false}
  if(patch.budgetUsd!==undefined) q.budgetScope??='group'
  if(patch.durationDays!==undefined)delete q.end
  if(patch.end!==undefined || patch.shiftEndDays)delete q.durationDays
  if(patch.shiftStartDays && q.end)delete q.durationDays
  for(const [k,v] of Object.entries(patch))if(Object.hasOwn(fields,k))q[k]=v
  const output=reason=>({q,reason})
  if(patch.durationDays!==undefined && patch.end && q.start && nights(q.start,patch.end)+1!==patch.durationDays){
    delete q.durationDays;delete q.end
    return output('dates')
  }
  for(const [key,offset] of [['start',patch.shiftStartDays],['end',patch.shiftEndDays]]){
    if(!offset) continue
    if(!q[key]||patch[key])return output('dates')
    q[key]=shift(q[key],offset)
  }
  if(q.durationDays&&q.start){q.end=shift(q.start,q.durationDays-1);delete q.durationDays}
  for (const key of ['start','end']) if(q[key]&&!check(q[key],date)){
    delete q[key];return output('dates')
  }
  q.children??=0;q.infants??=0;q.direct??=false;q.train??=false
  if(!q.origin)return output('origin')
  if(!q.start||!q.end||q.start<=localDay(now)||!check(q.start,date)||!check(q.end,date))return output('dates')
  const gap=nights(q.start,q.end)
  if(gap<1||gap>30)return output('dates')
  if(!q.adults||q.adults+q.children+q.infants>9||q.infants>q.adults)return output('party')
  if(!q.rooms||q.rooms>q.adults||q.adults>5*q.rooms)return output('rooms')
  if(!q.route)return output('route')
  if(q.route==='makkah'&&(q.medinaNights||q.train))return output('route')
  if(q.route==='makkah')q.medinaNights=0
  if(q.route!=='makkah'&&(!q.medinaNights||q.medinaNights>=gap))return output('split')
  if(q.budgetUsd)q.budgetScope??='group'
  if(q.maxWalkMeters||q.needsAccessibleRoom)return output('access')
  return output(null)
}
