// Exercise the exact binding guard from the manual deployment template without a production connection.
import { test } from 'node:test'
import { readFileSync } from 'node:fs'
import assert from 'node:assert/strict'
import vm from 'node:vm'

const source = readFileSync(new URL('../docs/deploy-iumrah-backend-active-sale.yml',import.meta.url), 'utf8')
const bindingCheck = source.slice(source.indexOf('function validateBase('),source.indexOf('function verifyVersion('))
const verify = vm.runInNewContext('(' + bindingCheck.trim() + ')', {check:assert.ok, DB:'test', CLIENT_DB:'main'})
const doc = {name:'KEPLER_ACTIVE_SALE_DOC_KEY',type:'secret_text'}
const defaults = ['BOOKINGS_DB','FLIGHTS_DB','HOTELS_MEDIA','TELEGRAM_ASSETS','PASSPORTS',
    'HOTEL_IMPORT_WORKFLOW','RESEND_API_KEY','ACCOUNT_EMAIL_FROM'].map(name => ({name}))
function production(...extra) {
  return {resources:{
    bindings:[...defaults,{name:'HOTELS_DB',type:'d1',id:'main'},...extra],
    script:{handlers:['fetch','scheduled'],named_handlers:[{name:'HotelImportWorkflow'}]},
    script_runtime:{assets:{raw_run_worker_first:true}}
  }}
}
test('accept only named secrets and require the document key', () => {
  verify(production(doc))
  verify(production(doc,...['KEPLER_ACTIVE_SALE_PAY_CONFIG','KEPLER_CONNECT_CONFIG',
    'KEPLER_CONNECT_WHATSAPP_TOKEN'].map(name=>({name,type:'secret_text'}))))
  assert.throws(()=>verify(production()))
  assert.throws(()=>verify(production({...doc,type:'plain_text'})))
  for(const name of ['KEPLER_IDENTITY_FIXTURE_MODE','KEPLER_BUSINESS_IDENTITY_MODE','KEPLER_FUTURE'])
    assert.throws(()=>verify(production(doc,{name,type:'secret_text'})))
})
test('production Business database remains isolated', () => {
  assert.throws(()=>verify(production(doc,{name:'BUSINESS_DB',type:'d1',id:'main'})))
  assert.ok(source.includes('HOTELS_DB: env.BUSINESS_DB'))
  assert.ok(source.includes('KEPLER_ACTIVE_SALE_DOC_KEY: env.KEPLER_ACTIVE_SALE_DOC_KEY'))
  assert.ok(source.includes("keep_bindings:['secret_text']"))
})
