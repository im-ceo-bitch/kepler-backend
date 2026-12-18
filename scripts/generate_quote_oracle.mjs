// Generate exact legacy contract/Smart Data oracles from canonical Business sources.
import fs from 'node:fs';import os from 'node:os';import path from 'node:path';import {pathToFileURL} from 'node:url';
const src=path.resolve(process.argv[2]||'');const read=n=>fs.readFileSync(path.join(src,n),'utf8');const tmp=fs.mkdtempSync(path.join(os.tmpdir(),'kepler-quote-oracle-'));
try{
 const gateway=read('booking-gateway.ts');
 const extract=(s,a,b)=>s.slice(s.indexOf(a),s.indexOf(b,s.indexOf(a)+a.length));
 const code=`import {tripSummaryForSnapshot} from ${JSON.stringify(pathToFileURL(path.join(src,'trip-summary-pricing.mjs')).href)};
let snapshot:any;let approved=false;export function fixture(s:any,a:boolean){snapshot=s;approved=a};async function unsealPricingSnapshot(){return snapshot};async function verifyRoomApproval(){return approved};
`+extract(gateway,'function sameNumber','// Internal capability')+extract(gateway,'export async function verifySavedPackageQuote','\n}',)+'\n}';
 fs.writeFileSync(path.join(tmp,'gateway.ts'),code);
 const room=read('room-approval.ts');
 fs.writeFileSync(path.join(tmp,'room.ts'),extract(room,'export function roomApprovalMatches','async function hash'));
 const smart=read('smart-configurator.ts');
 fs.writeFileSync(path.join(tmp,'smart.ts'),extract(smart,'type Leg','async function dataOffers'));
 const load=n=>import(pathToFileURL(path.join(tmp,n+'.ts')));
 const g=await load('gateway'),r=await load('room'),sm=await load('smart');
 const sc=JSON.parse(fs.readFileSync('tests/fixtures/pricing-parity.json','utf8'))[0].expected.snapshot;
 sc.bookingContract={legs:[{origin:'TAS',destination:'JED',departureDate:'2027-01-10'}],schedule:{outbound:{origin:'TAS',destination:'JED',departureAt:'2027-01-10T01:00:00+05:00',arrivalAt:'2027-01-10T05:00:00+03:00'}},makkahRoomId:'room-1'};
 const base={totalUsd:sc.totals.publicTotalUsd,perPilgrimUsd:sc.totals.publicPricePerPilgrimUsd,planId:sc.context.tier,input:{includeMadinah:false,travelers:sc.context.travelers},selection:{makkahHotelId:sc.selectedPricingInputs.makkahHotel.hotelId},stay:{makkahNights:sc.selectedPricingInputs.makkahHotel.nights},route:{originCode:'TAS',outboundDestination:'JED'},generatorTrace:{quoteId:sc.quoteId,outbound:{...sc.bookingContract.schedule.outbound,departureAt:'2027-01-09T20:00:00Z'},makkahHotel:{roomId:'room-1'}}};
 const booking=[];
 for(const [name,change] of [
 ['matching UTC',()=>{}],['tolerance 60 seconds',b=>b.generatorTrace.outbound.departureAt='2027-01-09T20:01:00Z'],['tolerance exceeded',b=>b.generatorTrace.outbound.departureAt='2027-01-09T20:01:01Z'],['legacy date fallback',(b,s)=>{delete s.bookingContract.schedule;b.generatorTrace.outbound.departureAt='2027-01-09T20:00:00Z'}],['missing quote ID',b=>delete b.generatorTrace.quoteId],['wrong quote ID',b=>b.generatorTrace.quoteId='wrong'],['wrong total',b=>b.totalUsd+=1],['per pilgrim',b=>b.perPilgrimUsd+=1],['wrong tier',b=>b.planId='standard'],['wrong room',b=>b.generatorTrace.makkahHotel.roomId='room-2'],['different hotel',b=>b.selection.makkahHotelId='other'],['nights',b=>b.stay.makkahNights++],['scope',b=>b.input.includeMadinah=true],['travelers',b=>b.input.travelers.adults++],['route',b=>b.route.originCode='SKD'],['supplier route',(b,s)=>s.bookingContract.schedule.outbound.origin='SKD'],['sandbox disallowed',(b,s)=>s.bookingAllowed=false],['capacity blocked',(b,s)=>s.roomPolicy.requiresAdultException=true],['missing contract',(b,s)=>delete s.bookingContract],['stale report',(b,s)=>s.tripSummary.totalUsd++],
 ['approved party',(b,s)=>{b.input.travelers.adults=6;s.context.travelers.adults=6;s.roomApproval={packageID:'fixture',revision:1}}],['unapproved party',(b,s)=>{b.input.travelers.adults=6;s.context.travelers.adults=6;s.roomApproval={packageID:'fixture',revision:1}}]
 ]){
 const b=structuredClone(base),s=structuredClone(sc);change(b,s);const approved=name==='approved party';g.fixture(s,approved);
 let verified,saved;try{verified=await g.verifyBookingQuote(b,'proof',{PACKAGE_QUOTE_SEAL_KEY:'fixture'})}catch(e){verified={error:e.message}}
 try{saved=await g.verifySavedPackageQuote(b,'proof',{PACKAGE_QUOTE_SEAL_KEY:'fixture'})}catch(e){saved={error:e.message}}
 booking.push({name,booking:b,snapshot:s,approved,verified,saved});
 }
 const travelers={adults:6,children:0,infants:0,rooms:1},req={adults:6,rooms:1},saved={input:{travelers,includeMadinah:false},stay:{makkahCheckIn:'2027-01-10',makkahCheckOut:'2027-01-15'},selection:{makkahHotelId:'makkah-1'}},rooms=[{city:'makkah',tariffSource:'production',prebookId:'pre1',hotelId:'makkah-1',checkin:'2027-01-10',checkout:'2027-01-15'}];
 const approvals=[];for(const [name,change] of [['matching',()=>{}],['sandbox',a=>a.rooms[0].tariffSource='sandbox'],['no prebook',a=>delete a.rooms[0].prebookId],['wrong hotel',a=>a.rooms[0].hotelId='other'],['wrong dates',a=>a.rooms[0].checkin='2027-01-11'],['wrong travelers',a=>a.request.adults=7],['two cities',a=>a.saved.input.includeMadinah=true]]){
 const a=structuredClone({saved,request:req,travelers,rooms});change(a);approvals.push({name,...a,expected:r.roomApprovalMatches(a.saved,a.request,a.travelers,a.rooms)});
 }
 const q={origin:'TAS',month:'2027-01',durationDays:7,both:true,firstCity:'JED'};
 const offer=(id,origin,destination,departureAt,price,transfers=0,durationMinutes=360)=>({id,origin,destination,departureAt,airlineCode:'HY',flightNumber:'335',durationMinutes,transfers,price});
 const out=[offer('o1','TAS','JED','2027-01-02T10:00:00+05:00',90),offer('o2','TAS','JED','2027-01-02T10:00:00+05:00',80,1),offer('night','TAS','JED','2027-01-02T23:00:00+05:00',60),offer('wrong','SKD','JED','2027-01-02T10:00:00+05:00',1),offer('expired','TAS','JED','2026-12-31T10:00:00+05:00',1),{...offer('rt','TAS','JED','2027-01-02T10:00:00+05:00',1),returnAt:'2027-01-09'}];
 const back=[offer('b1','MED','TAS','2027-01-08T10:00:00+03:00',100),offer('b2','MED','TAS','2027-01-09T10:00:00+03:00',80),offer('b3','MED','TAS','2027-01-04T10:00:00+03:00',20),offer('b4','MED','TAS','2027-01-08T10:00:00+03:00',1,1),offer('b5','JED','TAS','2027-01-08T10:00:00+03:00',1)];
 const data=[{query:q,out,back,today:'2027-01-01'},{query:{...q,both:false},out,back,today:'2027-01-01'},{query:{...q,month:'2027-02'},out,back,today:'2027-01-01'}].map(f=>({...f,expected:sm.rankSmartData(f.out,f.back,f.query,f.today)}));
 fs.writeFileSync('tests/fixtures/quote-contract-parity.json',JSON.stringify({booking,approvals,data},null,2)+'\n');
}finally{fs.rmSync(tmp,{recursive:true,force:true})}
