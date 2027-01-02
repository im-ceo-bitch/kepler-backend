'use strict'
// Synthetic inventory, never a quote. No package totals, no request IDs and
// no database access. Both the standalone preview and the disposable local
// Workers start from these facts. All fee and availability decisions are Kepler's.
const localDay = (ms, offset = 0) => new Date(ms + 5*3600000 + offset*86400000).toISOString().slice(0,10)
const second = t => Date.parse(t) / 1000
const origins = ['TAS','SKD','BHK','UGC','NMA','FEG','NCU','TMJ','KSQ','AZN','NAV']
const fares = [475,455,490,520,495,495,540,525,510,480,470]

function defaultQuery(nowMs = Date.now()) {
  return {origin:'TAS',start:localDay(nowMs,30),end:localDay(nowMs,39),
    adults:3,children:0,infants:0,rooms:1,route:'makkahFirst',medinaNights:2,direct:true,train:true}
}
function fixtureRows(query, nowMs = Date.now()) {
  const observedAt = Math.floor(nowMs / 1000)-60
  const {origin,start,end,route} = query
  const i = origins.indexOf(origin)
  const list = rows => ({state:rows.length?'ok':'empty',rows})
  const flights = []
  const advance = (second(start)-second(localDay(nowMs))) / 86400
  const length = (second(end)-second(start)) / 86400
  if(i >= 0 && Number.isInteger(advance) && advance >= 1 && advance <= 180 &&
     Number.isInteger(length) && length >= 1 && length <= 30 &&
     ['makkah','makkahFirst','madinahFirst'].includes(route)) {
    const leg = (number,departure,arrival,stops) => ({
      number:'DM'+number,dep:second(departure),arr:second(arrival),
      stops,carrier:'Demo Air',baggage:'20 kg'
    })
    // In this timetable only a connecting itinerary is published from AZN/NAV.
    const stops = i >= 9 ? 1 : 0
    const code = 101+i*10
    const fare = fares[i] + [0,5,10,20,15,10,5][(advance+5)%7] + (route==='madinahFirst'?20:0)
    flights.push({id:['lab',origin,route,start,end].join('-'),observedAt,expiresAt:observedAt+86400,fare,
      out:leg(code,start+'T08:00:00+05:00',start+(stops?'T14:15:00+03:00':'T11:30:00+03:00'),stops),
      home:leg(code+1,end+'T11:00:00+03:00',end+(stops?'T20:35:00+05:00':'T17:45:00+05:00'),stops)})
  }
  // Flat per-room nightly rates apply across the synthetic calendar.
  const hotels = [
    ['noor','Noor','Madinah',5,115,['wifi','parking','shuttle']],
    ['qamar','Qamar','Makkah',5,155,['wifi','parking','shuttle']],
    ['safa','Safa','Makkah',3,75,['wifi']],
    ['wadi','Wadi','Makkah',4,95,['wifi','parking']]
  ].map(([slug,name,city,stars,nightly,amenities])=>({
    id:'pilot-'+slug,name:'Demo · '+name,city,stars,capacity:4,room:'Demo · Quad',
    nightly,amenities,nights:null,arrival:null,departure:null,rooms:null,adults:null,
    observedAt,expiresAt:observedAt+14400
  }))
  return {v:1,flights:list(flights),makkah:list(hotels.filter(h=>h.city==='Makkah')),
    medina:route==='makkah'?null:list(hotels.filter(h=>h.city==='Madinah'))}
}

module.exports={defaultQuery,fixtureRows,localDay,origins}
