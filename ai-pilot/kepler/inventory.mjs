// Private service binding only. No provider, mobile token, user-specific table,
// write-capable route or shared production fallback is used by this adapter.
const safeID=/^(?!.*\.\.)[A-Za-z0-9_-][A-Za-z0-9_.~-]{0,159}$/
const plain=(v,max)=>typeof v==='string' && v.length<=max && v.trim()===v && v.length>0 &&
  !/[\p{Cc}\p{Cf}<>\u2028\u2029]/u.test(v)
const real=v=>typeof v==='number' && v>0 && v<=100000 && Number.isFinite(v)
const time=v=>typeof v==='string' && /^20\d\d-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?(?:Z|[+-]\d\d:\d\d)$/.test(v)
  ? Math.floor(Date.parse(v)/1000):NaN
const originDay=(t,offset)=>new Date((t+3600*offset)*1000).toISOString().slice(0,10)
const flightsSQL=`SELECT id,source_provider,outbound_origin,outbound_destination,outbound_date,
 inbound_origin,inbound_destination,inbound_date,itinerary_json,per_traveler_fare,observed_at
 FROM curated_flight_offers WHERE published=1 AND currency='USD' AND per_traveler_fare>0
 AND LENGTH(itinerary_json)<65536 AND (
 (outbound_origin=?1 AND outbound_destination=?2 AND outbound_date=?3 AND
 (inbound_origin IS NULL OR (inbound_origin=?4 AND inbound_destination=?1 AND inbound_date=?5))) OR
 (inbound_origin IS NULL AND outbound_origin=?4 AND outbound_destination=?1 AND outbound_date=?5))
 ORDER BY julianday(observed_at) DESC,per_traveler_fare,id LIMIT 28`
const hotelSQL=`SELECT h.id,h.name,h.stars,h.city,hp.nightly_price_usd AS price,hp.fetched_at,hp.expires_at,
 hp.status AS rate_status,hp.quote_nights,
 EXISTS(SELECT 1 FROM hotel_amenities a WHERE a.hotel_id=h.id
   AND LOWER(TRIM(a.amenity)) IN ('wi-fi','wifi','free wifi','free wi-fi','wireless internet')) AS wifi,
 EXISTS(SELECT 1 FROM hotel_amenities a WHERE a.hotel_id=h.id
   AND LOWER(TRIM(a.amenity)) IN ('parking','free parking','private parking','on-site parking')) AS parking,
 EXISTS(SELECT 1 FROM hotel_amenities a WHERE a.hotel_id=h.id
   AND LOWER(TRIM(a.amenity)) IN ('shuttle service','shuttle','free shuttle service')) AS shuttle,
 hp.quote_check_in,hp.quote_check_out,hp.quote_rooms,hp.quote_adults,
 (SELECT i.id FROM hotel_images i WHERE i.hotel_id=h.id
    ORDER BY i.is_cover DESC,i.position ASC,i.created_at ASC,i.id ASC LIMIT 1) AS imageId,
 (SELECT c.display_name FROM hotel_room_categories c WHERE c.hotel_id=h.id AND c.active=1
    ORDER BY c.max_guests DESC,c.position ASC,c.id ASC LIMIT 1) AS room,
 (SELECT MAX(max_guests) FROM hotel_room_categories c WHERE c.hotel_id=h.id AND c.active=1) AS capacity
 FROM hotels h LEFT JOIN hotel_price_cache hp ON hp.hotel_id=h.id
 WHERE h.status='published' AND h.lifecycle_state='published' AND h.city=?1 AND length(h.name)<=120
 ORDER BY (hp.status='fresh') DESC, julianday(hp.expires_at) DESC, h.id LIMIT 80`
function leg(raw,from,to,day,now){
  if(!raw||raw.origin!==from||raw.destination!==to || !Number.isInteger(raw.stops)||raw.stops<0||raw.stops>3 ||
     !plain(raw.flight_number,48)|| !/^[A-Z0-9 -]+$/.test(raw.flight_number))return
  const dep=time(raw.departure_at),arr=time(raw.arrival_at)
  if(!(dep>now && arr>dep && arr-dep<=48*3600) ||
     originDay(dep,['JED','MED'].includes(from)?3:5)!==day)return
  // Do not charge a night before arrival. This estimate covers same-day arrivals only.
  if(['JED','MED'].includes(to)&&originDay(arr,3)!==day)return
  return {number:raw.flight_number,dep,arr,stops:raw.stops,
    ...(plain(raw.airline,80)?{carrier:raw.airline}:{}),
    ...(plain(raw.baggage,120)?{baggage:raw.baggage}:{})}
}
function flight(row,params,now) {
  const [origin,dest,start,back,end]=params
  if(!plain(row.id,160)||!safeID.test(row.id)||!real(row.per_traveler_fare)||row.source_provider==='legacy_import')return
  let it
  try { it=JSON.parse(row.itinerary_json) }catch{return}
  if(!Array.isArray(it?.legs)||it.price?.currency!=='USD'||it.price?.status!=='verified'||
     !real(it.price.amount)||!(it.id||it.ignav_id))return
  const observedAt=Math.min(time(row.observed_at),time(it.observed_at))
  const expiresAt=observedAt+(row.source_provider==='ignav'?4:24)*3600
  if(!(observedAt<=now && expiresAt>now) || time(it.observed_at)>now || time(row.observed_at)>now)return
  const paired=row.inbound_origin!==null
  if(it.legs.length!==(paired?2:1))return
  const first=row.outbound_origin===origin
  const out=first?leg(it.legs[0],origin,dest,start,now):null
  const home=paired||!first?leg(it.legs.at(-1),back,origin,end,now):null
  if(first&&!out || (paired||!first)&&!home || (out&&home&&out.arr>=home.dep))return
  return {id:row.id,out,home,fare:row.per_traveler_fare,observedAt,expiresAt}
}
function room(h,now){
  if(!plain(h.id,160)||!safeID.test(h.id)||['team','client'].includes(h.id)||!plain(h.name,120)||!Number.isInteger(h.capacity)||h.capacity<1||h.capacity>12||
    !Number.isInteger(h.stars)||h.stars<1||h.stars>5||h.rate_status!=='fresh'||!real(h.price))return
  const observedAt=time(h.fetched_at),expiresAt=Math.min(time(h.expires_at),observedAt+86400)
  if(!(observedAt<=now&&expiresAt>now))return
  return {id:h.id,name:h.name,city:h.city,stars:h.stars,capacity:h.capacity,nightly:h.price,
    ...(plain(h.imageId,160)&&safeID.test(h.imageId)?{imageId:h.imageId}:{}),
    ...(plain(h.room,96)?{room:h.room}:{}),
    amenities:['wifi','parking','shuttle'].filter(k=>h[k]===1),nights:h.quote_nights,arrival:h.quote_check_in,departure:h.quote_check_out,rooms:h.quote_rooms,adults:h.quote_adults,
    observedAt,expiresAt}
}
const response=(content,status=200)=>Response.json(content,{status,headers:{'cache-control':'no-store'}})
export async function readInventory(req,env){
  const url=new URL(req.url)
  const p=url.searchParams, keys=['origin','destination','start','returnOrigin','end']
  const params=keys.map(k=>p.get(k))
  if(req.method!=='GET'||url.origin!=='https://kepler-internal.invalid'||url.pathname!=='/inventory/v1'||
     req.headers.get('x-iumrah-service')!=='travel-1'||url.hash||url.username||url.password||
     ['cookie','authorization','x-booking-token','origin','sec-fetch-site','x-family-session'].some(k=>req.headers.has(k))||
     [...p.keys()].length!==5||!params.every(Boolean)||!/^[A-Z]{3}$/.test(params[0])||
     ![params[1],params[3]].every(a=>['JED','MED'].includes(a))||
     ![params[2],params[4]].every(d=>/^20\d\d-\d\d-\d\d$/.test(d))||
     !(params[2]<params[4]))return response({error:'missing'},404)
  const now=Math.floor(Date.now()/1000)
  const db=env.PILOT_HOTELS_DB
  if(!db)return response({error:'unavailable'},503)
  const read=async(sql,values,project)=>{
    try {
      const result=await db.prepare(sql).bind(...values).all()
      if(result.success===false||!Array.isArray(result.results))throw Error()
      const rows=result.results.map(r=>project(r,now)).filter(Boolean)
      return {state:rows.length?'ok':result.results.length?'stale':'empty',rows}
    } catch{return {state:'unavailable',rows:[]}}
  }
  const [flights,makkah,medina]=await Promise.all([
    read(flightsSQL,params,(r,t)=>flight(r,params,t)),read(hotelSQL,['Makkah'],room),
    params[1]!==params[3]?read(hotelSQL,['Madinah'],room):null])
  return response({v:1,flights,makkah,medina})
}
