// Regenerate from the supplied canonical package-engine/src path. No production data.
import fs from 'node:fs';import os from 'node:os';import path from 'node:path';import {pathToFileURL} from 'node:url';
const src=process.argv[2];if(!src)throw Error('pass canonical package-engine/src');
const tmp=fs.mkdtempSync(path.join(os.tmpdir(),'kepler-oracle-'));
try {
 for(const n of ['itinerary-planner','booking-grants','care-requests','package-schedule'])fs.writeFileSync(path.join(tmp,n+'.ts'),fs.readFileSync(path.join(src,n+'.ts'),'utf8').replace(/from ['"]\.\/booking-grants['"]/g,'from "./booking-grants.ts"'));
 const load=n=>import(pathToFileURL(path.join(tmp,n+'.ts')));
 const {buildBookingItinerary}=await load('itinerary-planner');const {createCarePackageRequest}=await load('care-requests');const {packageJobsForTime}=await load('package-schedule');
 const NativeDate=Date;globalThis.Date=class extends NativeDate {constructor(...args){super(...(args.length?args:['2026-12-18T10:00:00Z']))}static now(){return new NativeDate('2026-12-18T10:00:00Z').getTime()}};
 const id='IUM-2026-ABCDEFG';const itinerary=[];
 const base={stay:{makkahNights:4,madinahNights:3},input:{includeMadinah:true},route:{originCode:'TAS',outboundDestination:'JED',returnOrigin:'MED'},hotelNames:{makkah:'Makkah Hotel',madinah:'Madinah Hotel'},generatorTrace:{outbound:{origin:'TAS',destination:'JED',departureAt:'2026-12-20T01:00:00+05:00',arrivalAt:'2026-12-20T05:00:00+03:00'},inbound:{origin:'MED',destination:'TAS',departureAt:'2026-12-27T18:00:00+03:00',arrivalAt:'2026-12-28T00:00:00+05:00'}}};
 function add(name,booking,lang='ru'){itinerary.push({name,booking,lang,expected:buildBookingItinerary(id,booking,lang)})}
 for(const l of ['ru','en-US','uz','uz-Cyrl','tr','id','ar','unknown'])add(l,base,l);
 for(const [name,patch] of [
 ['haramain',b=>b.includedServices=['haramainTrain']],['hotelFirst',b=>b.stayPolicy='hotelFirst'],['madinahFirst',b=>{b.generatorTrace.outbound.destination='MED';b.generatorTrace.inbound.origin='JED'}],['one-way',b=>{delete b.generatorTrace.inbound;b.input.flightTripType='oneWay'}],['old booking',b=>delete b.generatorTrace.inbound],['no trace',b=>delete b.generatorTrace],['makkah only',b=>{b.input.includeMadinah=false;b.stay.madinahNights=0;b.generatorTrace.inbound.origin='JED'}],['no ziyarat',b=>b.customization={ziyaratMakkah:false,ziyaratMadinah:false}],['afternoon check-in',b=>b.generatorTrace.outbound.arrivalAt='2026-12-20T09:00:00+03:00'],['late check-in',b=>b.generatorTrace.outbound.arrivalAt='2026-12-20T19:40:00+03:00'],['fallback airport names',b=>{delete b.generatorTrace.outbound.origin;delete b.generatorTrace.outbound.destination;delete b.generatorTrace.inbound.origin;delete b.generatorTrace.inbound.destination}]]){const b=structuredClone(base);patch(b);add(name,b)}
 const care=[];const minimal={firstName:' Aziz ',phone:'+998000000000',originCode:'tas',timingMode:'flexible_month',preferredMonth:'2027-01'};
 for(const [name,patch] of [['minimum',{}],['idempotency',{clientRequestID:'aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee',source:'telegram',configuration:{z:1,a:2}}],['bad id',{clientRequestID:'AAAAAAAA-bbbb-cccc-dddd-eeeeeeeeeeee'}],['numbers',{adults:'4.5',children:null,rooms:'0x2',hotelClass:'foo',budgetUSD:'100001'}],['exact',{timingMode:'exact_dates',exactStartDate:'2027-01-01',exactEndDate:'2027-01-05'}],['no contact',{firstName:''}],['bad origin',{originCode:'ABCD'}],['bad timing',{timingMode:'bad'}],['bad dates',{timingMode:'exact_dates'}],['inverted',{timingMode:'exact_dates',exactStartDate:'2027-01-05',exactEndDate:'2027-01-01'}],['bad month',{preferredMonth:'x'}],['bad scope',{scope:'x'}],['bad city',{firstSaudiCity:'x'}],['bad priority',{priority:'x'}],['bad transfer',{transferPreference:'x'}],['bad guide',{guidePreference:'x'}],['booleans',{includeESIM:false,directFlightsPreferred:'true',checkedBaggagePreferred:false}],['oversize',{configuration:{text:'X'.repeat(64001)}}]]){
  const input={...minimal,...patch};let normalized=null;
  const db={prepare(sql){return{bind(...args){if(sql.includes('INSERT OR IGNORE'))normalized=JSON.parse(args[28]);return this},async run(){return{meta:{changes:1}}},async first(){return null}}}};
  const response=await createCarePackageRequest(new Request('https://example.test/api/package/care-requests',{method:'POST',body:JSON.stringify(input)}),{HOTELS_DB:db});const body=await response.json();care.push({name,input,expected:normalized??{error:body.error}});
 }
 const schedule=Array.from({length:1440},(_,i)=>packageJobsForTime(NativeDate.UTC(2026,11,18,0,i)));
 fs.writeFileSync('tests/fixtures/migration-parity.json',JSON.stringify({itinerary,care,schedule},null,2)+'\n');
}finally{fs.rmSync(tmp,{recursive:true,force:true})}
