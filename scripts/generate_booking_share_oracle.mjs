// Generate parity vectors from the original TypeScript module (Node >=22.13).
import fs from 'node:fs';
import {stripTypeScriptTypes} from 'node:module';
import {createHash} from 'node:crypto';
const [source, output] = process.argv.slice(2);
if(!source||!output) throw new Error('usage: node generate_booking_share_oracle.mjs <booking-share.ts> <output>');
const original=fs.readFileSync(source,'utf8');
const mod=await import('data:text/javascript;base64,'+Buffer.from(stripTypeScriptTypes(original,{mode:'strip'})).toString('base64'));
const payload={booking:{status:'paid',input:{startDate:'2027-01-01',endDate:'2027-01-08',originCode:'TAS',travelers:[{passport:'PRIVATE'}]},route:{outboundDestination:'MED',returnOrigin:'JED'},hotelNames:{makkah:'Hotel A',madinah:'Hotel B'},stay:{makkahNights:4,madinahNights:3,makkahCheckIn:'2027-01-04',makkahCheckOut:'2027-01-08'},selection:{makkahHotelId:'hotel-a'},generatorTrace:{makkahHotel:{roomName:'Double'},outbound:{airline:'Flight Co',flightNumbers:['HY 100',5,'HY 200'],origin:'TAS',destination:'MED',departureAt:'2027-01-01T10:00:00+05:00'},inbound:{flightNumber:'HY 200'}},customization:{accompaniment:true,meals:'true',esim:true},documents:{visa:{type:'tourist_multiple',status:'issued'},tickets:{pnr:'PRIVATE-PNR'}},passport:'PRIVATE',email:'private@example.invalid'}};
const row=(status,payload_json)=>({status,payload_json:typeof payload_json==='string'?payload_json:JSON.stringify(payload_json)});
const vectors=[['normal',row('confirmed',payload)],['no payload',row('paid','broken JSON')],['null booking fallback',row('',{booking:null,status:'pending'})],['legacy selection',row('ready',{hotelSelection:{hotelName:'Legacy'},madinahHotelSelection:{hotelName:'Legacy B'},stay:{makkahNights:0,madinahNights:2}})],['malformed values',row('UNKNOWN',{input:{startDate:'2027-12-01Tgarbage',originCode:'tas'},hotelNames:{makkah:42},hotelSelection:{hotelName:'Ignored fallback'},stay:{makkahNights:2},generatorTrace:{outbound:{flightNumber:'<script>',arrivalAt:'2027-02-01'}},customization:{meals:1}})],['null nights',row('paid',{hotelNames:{makkah:'A'},stay:{makkahNights:'4'},selectionDetails:{madinahHotel:{name:'B'}}})],['unicode and cap',row('in_trip',{hotelNames:{makkah:'  '+ 'é'.repeat(120)+'  '},stay:{makkahNights:4.0}})],...['new','pending','requested','checking','availability_confirmed','awaiting_payment','pending_payment','paid','confirmed','paid_confirmed','payment_confirmed','documents_ready','ready','traveling','cancelled','completed'].map(s=>['alias '+s,row(s,{})])].map(([name,row])=>({name,row,expected:mod.publicBookingProjection(row)}));
const primary=row('paid',payload);
const operations={status:'ready'};
const flights=[{direction:'outbound',airline_name:'Verified',flight_number:'SV 222',departure_airport_iata:'TAS',arrival_airport_iata:'MED',scheduled_departure_local:'2027-01-01T12:00:00+05:00',scheduled_arrival_local:'2027-01-01T15:00:00+03:00',verified_at:'2026-12-01'},{direction:'return',flight_number:'UNVERIFIED',verified_at:null}];
const document=(kind,state,slots)=>({kind,state,slots:JSON.stringify(slots)});
const full=[document('visa','published',['visa:1','visa:2']),document('ticket','published',['ticket:inbound:1','ticket:outbound:1','ticket:inbound:2','ticket:outbound:2'])];
const variants=[['all ready',full,2],['missing passenger',full,3],['not published',[document('visa','draft',['visa:1']),document('ticket','draft',['ticket:inbound:1','ticket:outbound:1'])],1],['no travelers',full,0],['too many travelers',full,61],['invalid slots',[document('visa','published',['visa:01','visa:0','ticket:inbound:1']),document('ticket','published',['visa:1'])],1],['malformed slots',[{kind:'visa',state:'published',slots:'bad json'}],1]];
for(const [name,docs,count] of variants){
 const share={booking_id:'IUM-2026-AB23456',expires_at:'2099-01-01T00:00:00Z',revoked_at:null};
 const db=(queries)=>({prepare(sql){const result=queries.find(([needle])=>sql.includes(needle));if(!result)throw new Error(sql);return {bind(){return this},first:async()=>result[1],all:async()=>({results:result[1]})}}});
 const env={BOOKINGS_DB:db([['FROM booking_public_shares',share],['FROM bookings',primary]]),HOTELS_DB:db([['FROM pilgrim_trips',operations],['FROM trip_flights',flights],['FROM booking_travel_documents',docs],['FROM booking_travelers',{n:count}]])};
 const url=new URL('https://example.invalid/api/package/shares/'+ 'A'.repeat(43));const r=await mod.handleBookingShare(new Request(url),env,url);if(r.status!==200)throw new Error('legacy failed '+name);
 vectors.push({name,row:primary,operation:operations,flights,docs,count,expected:(await r.json()).trip});
}
fs.writeFileSync(output,JSON.stringify(vectors,null,2)+'\n');console.log(`${vectors.length} original TypeScript parity vectors; SHA256 ${createHash('sha256').update(original).digest('hex')}`);
