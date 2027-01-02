// Prints a synthetic wire fixture encoded by the release Wasm for the iOS decoder test.
import {readFileSync} from 'node:fs'
import {initSync,Events,validate_turn} from '../gateway/pkg/kepler_ai_gateway.js'
import assert from 'node:assert/strict'
initSync({module:readFileSync(new URL('../gateway/pkg/kepler_ai_gateway_bg.wasm',import.meta.url))})
const id='f552af7c-bbc1-4909-9366-2b1c39ff1c20'
const chat={v:1,runId:id,locale:'ru',mode:'chat',messages:[{role:'user',text:'Мекка'}]}
assert.ok(validate_turn(JSON.stringify(chat)))
assert.equal(validate_turn(JSON.stringify({...chat,bookingToken:'invalid'})),'')
const out=new Events(id)
for(const e of [{type:'start'},{type:'search'},{type:'hotels',hotels:[{id:'demo-1',city:'Makkah',name:'Demo • مكة',stars:4}]},
    {type:'delta',text:'Мекка'},{type:'done'}]){
  const value=out.push(JSON.stringify(e))
  assert.ok(value)
  console.log(value)
}
out.free()
