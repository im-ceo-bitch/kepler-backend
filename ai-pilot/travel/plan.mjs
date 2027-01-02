import {privateJSON} from '../io.mjs'
import { draft, nights, shift, parseContext } from './intent.mjs'
import { renderTrip } from './render.mjs'
import { explain } from './copy.mjs'

const second=()=>Math.floor(Date.now()/1000)
const limit=(n,low,high)=>Number.isFinite(n)&&n>=low&&n<=high
const clean=(s,n)=>typeof s==='string' && s.length<=n && !!s.trim() && !/[\p{Cc}\p{Cf}<>\u2028\u2029]/u.test(s)
const fresh=(r,now)=>Number.isInteger(r.observedAt)&&Number.isInteger(r.expiresAt)&&
  limit(r.observedAt,now-86400,now)&&r.expiresAt>now
const cost=v=>limit(v,0.01,100000)
const cities=q=>({destination:q.route==='madinahFirst'?'MED':'JED',returnOrigin:q.route==='makkahFirst'?'MED':'JED'})
const count=q=>q.adults+q.children+q.infants
const byCost=(a,b)=>a.fare-b.fare||a.stops-b.stops
async function load(env,q,signal) {
  const {destination,returnOrigin}=cities(q)
  const keys=new URLSearchParams({origin:q.origin,destination,start:q.start,returnOrigin,end:q.end})
  // Only the private service binding receives a route. No public fetch fallback.
  const {ok,value:data}=await privateJSON(env.KEPLER,'https://kepler-internal.invalid/inventory/v1?'+keys,
    {headers:{'x-iumrah-service':'travel-1'},redirect:'manual'},signal,8000,256000)
  if(!ok || data?.v!==1) throw Error('schema')
  return data
}
function pairFlights(rows,now){
  const legOk=r=>!r || (Number.isInteger(r.dep)&&r.dep>now&&Number.isInteger(r.arr)&&r.arr>r.dep&&
    Number.isInteger(r.stops)&&limit(r.stops,0,3)&&clean(r.number,48))
  const cleanRows=rows.filter(r=>fresh(r,now)&&cost(r.fare)&&clean(r.id,160)&&legOk(r.out)&&legOk(r.home))
  const pairs=[]
  const pair=(a,b)=>{
    if(a.out.arr>=b.home.dep)return
    pairs.push({outID:a.id,homeID:b.id,out:a.out,home:b.home,fare:a===b?a.fare:a.fare+b.fare,stops:a.out.stops+b.home.stops,
      observedAt:Math.min(a.observedAt,b.observedAt),expiresAt:Math.min(a.expiresAt,b.expiresAt,a.out.dep)})
  }
  for(const a of cleanRows)if(a.out){
    if(a.home)pair(a,a)
    else for(const b of cleanRows)if(!b.out && b.home && b.id!==a.id)pair(a,b)
  }
  return pairs.sort(byCost)
}
function eligible(rows,q,city,now){
  const m=city==='Makkah'
  const first=m===(q.route!=='madinahFirst')
  const n=m?nights(q.start,q.end)-q.medinaNights:q.medinaNights
  const arrive=first?q.start:shift(q.end,-n),leave=shift(arrive,n)
  const usable=rows.filter(h=>fresh(h,now)&&h.city===city&&clean(h.id,160)&&clean(h.name,120)&&
    Number.isInteger(h.stars)&&limit(h.stars,q.minStars||1,5)&&cost(h.nightly)&&
    (!q.amenity || (Array.isArray(h.amenities) && h.amenities.includes(q.amenity)))&&
    (h.nights==null||h.nights===n)&&
    (h.arrival==null||h.arrival===arrive)&&(h.departure==null||h.departure===leave)&&
    (h.rooms==null||h.rooms===q.rooms)&&(h.adults==null||h.adults===q.adults))
  const hotels=usable.filter(h=>Number.isInteger(h.capacity)&&h.capacity*q.rooms>=count(q))
    .sort((a,b)=>a.nightly-b.nightly||b.stars-a.stars)
  return {hotels,missingCapacity:usable.length>0&&!hotels.length}
}
function price(q,f,a,b,priceEstimate) {
  const n=nights(q.start,q.end)-q.medinaNights
  const tier=a.stars>=5?'luxury':a.stars===4?'comfort':'standard'
  // Match the public estimates in Kepler's package engine. Only server-selected
  // amounts are supplied, never prices from the tool arguments or prior text.
  const input={tier,tripType:'roundTrip',includeMadinah:!!b,
    travelers:{adults:q.adults,children:q.children,infants:q.infants,rooms:q.rooms},
    journeyFare:{currency:'USD',fareScope:'perPassenger',amount:f.fare},
    makkahHotel:{amountUsd:a.nightly,nights:n},
    ...(b?{madinahHotel:{amountUsd:b.nightly,nights:q.medinaNights}}:{}),
    includeHaramainTrain:q.train,haramainFareClass:'economy',
    haramainTicketCount:q.train?q.adults+q.children:0}
  const estimate=priceEstimate(input)
  const totalCents=Math.round(estimate.totalPackagePrice*100)
  const perPersonCents=Math.round(estimate.pricePerPerson*100)
  if(estimate.currency!=='USD'||estimate.bookingAllowed!==false||estimate.isEstimated!==true||
    !Number.isSafeInteger(totalCents)||!Number.isSafeInteger(perPersonCents)||
    !limit(totalCents,1,1e12)||perPersonCents<=0||Math.abs(totalCents-perPersonCents*count(q))>count(q))throw Error('estimate')
  return {input,fees:{totalCents,perPersonCents}}
}
function filterOptions(q,inventory,clock,priceEstimate) {
  const now=clock()
  const sources=[inventory.flights,inventory.makkah,...(q.medinaNights?[inventory.medina]:[])]
  if(sources.some(x=>!['empty','ok','stale','unavailable'].includes(x?.state)||
    !Array.isArray(x.rows)||x.rows.length>80||(x.state==='ok')!==!!x.rows.length))return {reason:'unavailable'}
  const has=k=>sources.some(x=>x.state===k)
  if(has('unavailable'))return {reason:has('ok')?'partial':'unavailable'}
  if(has('stale'))return {reason:'stale'}
  if(has('empty'))return {reason:inventory.flights.state==='ok'?'partial':'empty'}
  const pairs=pairFlights(inventory.flights.rows,now)
  if(!pairs.length)return {reason:'empty'}
  const flights=pairs.filter(f=>!q.direct||f.stops===0)
  if(!flights.length)return {reason:'direct'}
  const mk=eligible(inventory.makkah.rows,q,'Makkah',now)
  const md=q.medinaNights?eligible(inventory.medina.rows,q,'Madinah',now):{hotels:[null]}
  if(mk.missingCapacity||md.missingCapacity)return {reason:'capacity'}
  if(!mk.hotels.length||!md.hotels.length)return {reason:'hotel'}
  const match=h=>h?.name.toLowerCase().includes(q.hotelName?.toLowerCase())
  const stays=[]
  // Preserve the lowest price within every pricing tier before truncation.
  for(const a of mk.hotels){
    const choices=q.hotelName&&!match(a)?md.hotels.filter(match):md.hotels
    for(const b of choices.slice(0,3))stays.push([a,b])
  }
  if(!stays.length)return {reason:'hotel'}
  const byTier=new Map()
  for(const stay of stays){
    const tier=Math.max(3,stay[0].stars)
    if(!byTier.has(tier))byTier.set(tier,[])
    byTier.get(tier).push(stay)
  }
  const value=([a,b])=>a.nightly*(nights(q.start,q.end)-q.medinaNights)+(b?.nightly||0)*q.medinaNights
  const shortlist=[...byTier.values()].flatMap(x=>x.sort((a,b)=>value(a)-value(b)).slice(0,3))
  const variants=[],seen=new Set()
  for(const f of flights){
    const key=JSON.stringify([f.out.number,f.home.number,f.out.dep,f.home.dep])
    if(seen.has(key))continue
    seen.add(key)
    for(const [a,b] of shortlist){
      const {fees,input}=price(q,f,a,b,priceEstimate)
      const rows=[a,f,...(b?[b]:[])]
      variants.push({f,a,b,input,
        observedAt:Math.min(...rows.map(r=>r.observedAt)),
        offer:{id:crypto.randomUUID(),origin:q.origin,...cities(q),start:q.start,end:q.end,
          adults:q.adults,children:q.children,infants:q.infants,rooms:q.rooms,
          makkahNights:nights(q.start,q.end)-q.medinaNights,medinaNights:q.medinaNights,
          outbound:f.out.number,inbound:f.home.number,stops:f.stops,
          makkahHotel:a.name,...(b?{medinaHotel:b.name}:{}),...fees,
          expiresAt:Math.min(now+900,...rows.map(r=>r.expiresAt))}
      })
    }
    if(seen.size===3)break
  }
  variants.sort((a,b)=>a.offer.totalCents-b.offer.totalCents||a.offer.stops-b.offer.stops)
  const threshold=q.budgetUsd ? q.budgetUsd*100*(q.budgetScope==='person'?count(q):1) : Infinity
  const fits=variants.filter(x=>x.offer.totalCents<=threshold)
  const choice=fits.length?fits.slice(0,3):variants.slice(0,1)
  const expiresAt=Math.min(...choice.map(x=>x.offer.expiresAt))
  if(expiresAt<=clock())return {reason:'stale'}
  return {reason:fits.length?'ready':'overBudget',choice,offers:choice.map(x=>x.offer),
    expiresAt,observedAt:Math.min(...choice.map(x=>x.observedAt))}
}

// Each selection reuses the exact same inventory and pricing path as search.
export async function recalculate(ctx,q) {
  const {env,signal,priceEstimate}=ctx
  const clock=ctx.travelClock??second
  const data=await load(env,q,signal)
  signal.throwIfAborted()
  const result=filterOptions(q,data,clock,priceEstimate)
  if(result.choice && ctx.turn?.travel?.render===1) result.rich=renderTrip(q,result.choice,ctx.priceBreakdown)
  return result
}

export async function planTrip(ctx,updates) {
  const {turn,signal,check}=ctx
  const clock=ctx.travelClock??second
  const {q,reason}=draft(parseContext(turn.travel.context),updates,!!turn.travel.query,clock()*1000)
  let result={reason}, status='clarify'
  if(!reason){
    try {
      result=await recalculate(ctx,q)
    } catch { signal.throwIfAborted();result={reason:'unavailable'} }
    status=['hotel','capacity','direct'].includes(result.reason)?'empty':result.reason
  }
  await check()
  signal.throwIfAborted()
  if(result.expiresAt<=clock()){status='stale';result={reason:'stale'}}
  const {offers=[],observedAt=clock(),expiresAt}=result
  const travel={v:1,context:JSON.stringify(q),revision:q.revision,status,source:'pilot',observedAt,expiresAt,offers}
  if(turn.travel.render===1 && result.rich) travel.rich=result.rich
  return {travel,text:explain(turn.locale,result.reason,q,offers)}
}
