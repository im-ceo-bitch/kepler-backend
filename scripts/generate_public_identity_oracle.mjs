const {handlePublicIdentityRequest,publicIdentityURL}=await import((await import('node:url')).pathToFileURL(process.argv[2]).href);
const scenarios=[
{row:{booking_id:'legacy',booking_number:7,status:'paid',updated_at:'2026-01-01'},payload:{booking:{input:{originCode:'TAS',arrivalAirportCode:'JED',startDate:'2026-01-02'},selectionDetails:{flight:{airline:'Airline',returnOrigin:'MED',outboundDepartureTime:'10:00'},makkahHotel:{name:'Hotel'}},secret:'private'}}},
{row:{booking_id:'modern',booking_number:'123',status:'completed',updated_at:'2026-01-01',end_date:'2026-01-08'},payload:{generatorTrace:{outbound:{origin:'SKD',destination:'JED',airline:'New',departureAt:'08:00',arrivalAt:'12:00'},inbound:{origin:'MED',destination:'TAS',departureAt:'13:00',arrivalAt:'17:00'},madinahHotel:{hotelName:'Trace Hotel'}},selectionDetails:{flight:{airline:'Old'}},hotelNames:{makkah:'First'},hotelSelection:{hotelName:'Second'}}},
{row:{booking_id:'empty',status:'new'},payload:{}},
{row:{booking_id:'other',status:'documents_ready',booking_number:0},payload:{flight:'Summary',route:{originCode:'TAS',returnOrigin:'MED'},madinahHotelSelection:{hotelName:'Selection Hotel'}}}
];
const outputs=[];
for (const scenario of scenarios){
 const person={id:123456,first_name:'Test',last_name:'Pilgrim',display_name:''};
 const env={PACKAGE_QUOTE_SEAL_KEY:'fixture-key',HOTELS_DB:{prepare(q){return {bind(){return {first:async()=>person,all:async()=>({results:[scenario.row]})}}}}},BOOKINGS_DB:{prepare(){return {bind(){return {first:async()=>({payload_json:JSON.stringify(scenario.payload)})}}}}}};
 const url=new URL((await publicIdentityURL(env,123456)).replace('/id/','/api/package/public/id/'));
 const res=await handlePublicIdentityRequest(new Request(url),env,url);if(!res.ok)throw Error('original failed');
 const data=await res.json();outputs.push({...scenario,person,expected:data});
}
console.log(JSON.stringify(outputs,null,2));
