// Run against the exact canonical Business extraction, not a reimplementation.
// node scripts/generate_legacy_hotel_oracle.mjs /path/to/canonical-business
import {readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {runInNewContext} from 'node:vm';
const base=process.argv[2];
if(!base) throw new Error('canonical-business directory required');
const hotel=readFileSync(join(base,'Backend/HotelsWorker/src/index.js'),'utf8');
const core=join(base,'Backend/IumrahBackend/core');
const web=readFileSync(join(core,'app/api/account/dashboard/route.js'),'utf8');
const account=readFileSync(join(core,'lib/iumrah-account.js'),'utf8');
function block(src,start,end){const a=src.indexOf(start),b=src.indexOf(end,a);if(a<0||b<0)throw Error(start);return src.slice(a,b);}
const code=[block(hotel,'function cleanText(value,','function detectUmrahCity('),block(hotel,'function isStructuredNoiseText(','function canonicalAmenity('),block(hotel,'function decodePilgrimID(','function validPassword('),block(account,'export function formatIumrahID(','export function accountToken(').replace('export ',''),block(web,'function object(value)','export async function GET(')].join('\n');
// Extract the original profile branch's validation and response fields verbatim.
const profile=block(hotel,'const firstName=safeHumanText(payload.firstName,120)','await env.HOTELS_DB.prepare(\'UPDATE pilgrims SET first_name=');
const api=runInNewContext(code+`\nfunction profile(payload){if(!payload)return {error:'INVALID_JSON'}; const json=(x)=>x; ${profile} return {firstName,lastName,displayName,phone,email,telegram,whatsapp};}\n({profile,tripDetailSummary,decode:(p)=>decodePilgrimID(p?.iumrahID||p?.id)})`);
const ids=[{},null,{iumrahID:'00000123'},{id:123456},{iumrahID:' 123456 '},{iumrahID:'12345'},{iumrahID:'123456789'},{iumrahID:'abc123456'},{iumrahID:0,id:234567},{iumrahID:'00000000'}];
const profiles=[null,false,{},[],{firstName:'   ',lastName:'A'},{firstName:'A',lastName:'B'},{firstName:'  Абу   Бакр ',lastName:' Сиддик ',phone:' +998 90 ',email:'TEST@EXAMPLE.INVALID',telegram:' @abc ',whatsapp:' 1 '},{firstName:'__typename',lastName:'A'},{firstName:'{"name":1}',lastName:'A'},{firstName:'A\0B',lastName:'C',phone:'1\0 2'},{firstName:'X'.repeat(121),lastName:'Y',email:'a'.repeat(221)},{firstName:123,lastName:true,phone:42},{firstName:'محمد',lastName:'علي'},{firstName:'A',lastName:'B',telegram:['one','two']}];
const dashboard=[null,{},[],{trip:{bookingID:'B1',bookingDisplayNumber:'0008',status:'payment_pending',pilgrimID:123456,startDate:'2027-01-01',endDate:'2027-01-10'}},{booking:{id:'B2',status:'paid',input:{originCode:'TAS',startDate:'2027-01-02',endDate:'2027-01-12'},route:{outboundDestination:'JED',returnOrigin:'MED',returnDestination:'TAS'},flight:'Summary',hotelNames:{makkah:'M',madinah:'N'}}},{trip:{bookingID:'primary',pilgrimID:'ID-123456'},booking:{id:'fallback',route:{originCode:'TAS'},selectionDetails:{flight:{outboundOrigin:'NMA',outboundDestination:'MED',airline:'HY',outboundAt:'legacy',outboundDepartureAt:'primary',inboundAt:'legacy-return',returnDepartureAt:'primary-return'},makkahHotel:{name:'Fallback M'},madinahHotel:{name:'Fallback N'}},hotelNames:{makkah:'Primary M'}}},{trip:{bookingID:123, pilgrimID:'',status:false},booking:{id:'B3',status:'draft',selectionDetails:{flight:{airline:12}}}}];
const vectors={ids:ids.map(input=>({input,expected:api.decode(input)})),profiles:profiles.map(input=>({input,expected:api.profile(input)})),dashboard:dashboard.map(input=>({input,expected:api.tripDetailSummary(input)}))};
writeFileSync(new URL('../tests/fixtures/legacy-hotel-oracle.json',import.meta.url),JSON.stringify(vectors,null,2)+'\n');
console.log(`${ids.length+profiles.length+dashboard.length} source oracle vectors`);
