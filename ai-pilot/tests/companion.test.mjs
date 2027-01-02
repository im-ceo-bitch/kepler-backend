import test from 'node:test'
import assert from 'node:assert/strict'
import {privateConversation, containsPrivateInput, companionRules} from '../companion.mjs'
import {responseBody} from '../responses.mjs'
test('pilot omits confidential document and payment material from model requests',()=>{
  for(const text of ['2027-01-03 4242 4242 4242 4242','Passport AB1234567','паспорт 123456789','جواز ١٢٣٤٥٦٧','paspor 1234567','Test 4242-4242 4242 4242','IUM-1234-ABCDEFG','cvv 123','OTP: 123456','Bearer abcde1234567890123','sk-sampleDummyCredential12345']){
    assert.equal(containsPrivateInput(text),true)
    assert.equal(privateConversation({messages:[{role:'user',text},{role:'assistant',text:'Trip'},{role:'user',text:'Earlier'}]}),true)
    assert.equal(privateConversation({messages:[],travel:{context:JSON.stringify({hotelName:text})}}),true)
  }
})
test('normal dates, routes, amounts, phone-free planning and document questions still work',()=>{
  assert.equal(privateConversation({messages:[],travel:{context:JSON.stringify({draftId:'12345678-1234-4123-8123-456789012345'})}}),false)
  for(const text of ['TAS JED 2027-01-03 2027-01-10','2027-01-03 — 2027-01-10', '3 adults, $12500', 'Вылет 12:30. Нужны документы?', 'What is in my wallet?', 'TAS → JED, 2027-12-01','01/02/27 – 14/02/27']){
    assert.equal(containsPrivateInput(text),false)
  }
})
test('companion limitations declared on every model call including summaries',()=>{
  for(const summarizing of [true,false]) for(const travel of [null,{v:1,controls:1}]){
    const body=responseBody('local-test',[], 'ru', summarizing,travel)
    assert.equal(body.store,false)
    assert.ok(body.instructions.includes(companionRules))
    assert.deepEqual(body.input,[])
  }
})
