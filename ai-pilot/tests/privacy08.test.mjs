import {test} from 'node:test'
import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'
import {containsPrivateInput, privateConversation} from '../companion.mjs'
const rows=JSON.parse(readFileSync(new URL('./privacy08.json', import.meta.url)))
for (const bucket of ['blocked','ordinary']) {
  test('08 '+bucket+' shared native corpus, previous messages and filters',()=>{
    for(const [i,text] of rows[bucket].entries()){
      const expected=bucket==='blocked'
      assert.equal(containsPrivateInput(text),expected,'text '+i)
      assert.equal(privateConversation({messages:[{role:'user',text},{role:'user',text:'Continue'}]}),expected,'history '+i)
      assert.equal(privateConversation({messages:[],travel:{context:JSON.stringify({hotelName:text})}}),expected,'hotel '+i)
    }
  })
}
