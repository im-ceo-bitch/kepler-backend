// Offline proposal checks. No real model, network or mutations.
import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'
import {test} from 'node:test'
import {perform, responseBody, PilotError} from '../responses.mjs'
import {initSync,validate_turn,Events} from '../gateway/pkg/kepler_ai_gateway.js'

initSync({module:readFileSync(new URL('../gateway/pkg/kepler_ai_gateway_bg.wasm',import.meta.url))})
const capabilities={v:1,render:1,controls:1}
const kinds=['review','edit','trips','care']
const languages=['ru','en','uz','uz-cyrl','ar','tr','id','ms']
const call=kind=>({type:'function_call',namespace:'iumrah',id:'fc',call_id:'call_123',name:'suggest_action',
  arguments:JSON.stringify({kind}),status:'completed'})
const provider={model:'local-model',accessToken:'never-serialized',revision:42}
const draftId=crypto.randomUUID()
const answer=(...output)=>new Response('data: '+JSON.stringify({type:'response.completed',response:{
  model:provider.model,status:'completed',output}})+'\n\n',{headers:{'Content-Type':'text/event-stream'}})
const request=(locale='ru',travel=capabilities)=>({v:1,mode:'chat',locale,travel,
  runId:crypto.randomUUID(),messages:[{role:'user',text:'Покажите варианты'}]})

function fixture(turn,output,stop=false) {
  const requests=[],frames=[],controller=new AbortController()
  const execute=async()=>{
    const normalized=validate_turn(JSON.stringify(turn))
    assert.ok(normalized,'Expected valid client negotiation')
    const input=JSON.parse(normalized),machine=new Events(input.runId)
    if(input.travel?.render===1 && input.travel?.controls===1 && !input.travel?.query)machine.enable_controls()
    const emit=event=>{
      const line=machine.push(JSON.stringify(event))
      assert.ok(line,'Rust rejected '+event.type)
      frames.push(JSON.parse(line))
      if(stop && event.type==='action') controller.abort()
    }
    const forbidden=()=>{throw Error('Unexpected mutation or data lookup')}
    try {
      emit({type:'start'})
      await perform({
        provider,turn:input,emit,signal:controller.signal,check:async()=>controller.signal.throwIfAborted(),
        searchHotels:forbidden,remember:forbidden,priceEstimate:forbidden,
        env:new Proxy({},{get:forbidden}),inference:async(_,init)=>{
          requests.push(JSON.parse(init.body))
          assert.equal(requests.length,1,'a suggestion needs no follow-up model call')
          return answer(...output)
        }
      })
      emit({type:'done'})
    } finally { machine.free() }
  }
  return {requests,frames,execute}
}

test('control negotiation is explicit, numeric and bound to render v1',()=>{
  for (const v of [null,false,true,'1',0,2,-1,1.5,{},[]]) {
    assert.equal(validate_turn(JSON.stringify(request('ru',{v:1,render:1,controls:v}))), '')
  }
  for (const travel of [{v:1,controls:1},{...capabilities,action:{kind:'trips'}},{...capabilities,bookingID:'x'}]) {
    assert.equal(validate_turn(JSON.stringify(request('ru',travel))), '')
  }
  const allowed=JSON.parse(validate_turn(JSON.stringify(request())))
  assert.deepEqual(allowed.travel,capabilities)
  for(const patch of [{booking:'commit'},{action:'review'},{mode:'hotels',messages:[],city:'Makkah'}]) {
    assert.equal(validate_turn(JSON.stringify({...request(),...patch})), '')
  }
})

test('exactly four local suggestions, one strict tool and a bounded localized explanation',async()=>{
  for(const kind of kinds) {
    const texts=new Set()
    for(const locale of languages) {
      const travel={...capabilities,context:JSON.stringify({draftId,revision:6,origin:'TAS'})}
      const turn=request(locale,travel)
      const pre={type:'message',phase:'commentary',role:'assistant',content:[{type:'output_text',text:'hidden preamble'}]}
      const c=fixture(turn,[pre,call(kind)])
      await c.execute()
      const [req]=c.requests
      assert.equal(req.store,false)
      assert.equal(req.parallel_tool_calls,false)
      assert.deepEqual(req.tools[0].tools.map(x=>x.name),['search_hotels','plan_trip','suggest_action'])
      const schema=req.tools[0].tools.at(-1)
      assert.equal(schema.strict,true)
      assert.deepEqual(schema.parameters,{type:'object',additionalProperties:false,
        required:['kind'],properties:{kind:{type:'string',enum:kinds}}})
      assert.ok(req.instructions.includes('TAS'))
      const raw=JSON.stringify(req)
      for (const value of [draftId,turn.runId,provider.accessToken,'bookingID','draftId','receiptId'])
        assert.ok(!raw.includes(value),value)
      assert.deepEqual(c.frames.map(x=>x.type),['start','search','action','delta','done'])
      assert.deepEqual(c.frames.map(x=>x.seq),[1,2,3,4,5])
      assert.ok(c.frames.every(x=>x.runId===turn.runId&&x.v===1))
      assert.deepEqual(c.frames[2].action,{kind,v:1})
      const text=c.frames[3].text
      assert.ok(text.length>10 && Buffer.byteLength(text)<1024)
      assert.doesNotMatch(text,/hidden preamble|https?:|never-serialized/)
      texts.add(text)
    }
    assert.equal(texts.size,8)
  }
})

test('legacy and unnegotiated clients cannot be shown or tricked into actions',async()=>{
  for (const travel of [null,{v:1},{v:1,render:1}]) {
    const turn=request('en',travel)
    if(!travel) delete turn.travel
    const c=fixture(turn,[call('review')])
    await assert.rejects(c.execute,e=>e instanceof PilotError && e.code==='incomplete')
    assert.equal(c.requests[0].tools[0].tools.length,travel?2:1)
    assert.deepEqual(c.frames.map(x=>x.type),['start'])
  }
  const summary=responseBody(provider.model,[],'en',true,capabilities)
  assert.equal(summary.tools,undefined)
  const manual=responseBody(provider.model,[],'en',false,{...capabilities,query:{}})
  assert.ok(!manual.tools[0].tools.some(t=>t.name==='suggest_action'))
})

test('foreign fields, unknown directions, malformed calls and ambiguous arguments never become actions',async()=>{
  const invalid=[
    '{"kind":"commit_booking"}','{"kind":"booking"}','{"kind":"review","id":"x"}',
    '{"kind":"care","url":"https://example.invalid"}','{"kind":"care","kind":"trips"}',
    '{"kind":"review","__proto__":{}}','{"kind":"TRIPS"}','{"kind":"care "}',
    '{"kind":null}','{"kind":["trips"]}','{"kind":1}','{}','null','[1]','"care"',
    '{"kind":"care"}\n{}',' '.repeat(128)+'{"kind":"edit"}','{"kind":"care"}\u0000'
  ]
  const bad=invalid.map(args=>[{...call('review'),arguments:args}])
  bad.push([call('trips'),call('care')],[{...call('review'),name:'commit_booking'}],
    [{...call('review'),call_id:'\n'}],[{...call('review'),status:'in_progress'}],
    [{...call('review'),arguments:{kind:'care'}}],
    [call('review'),{type:'message',role:'assistant',content:[]}])
  for(const output of bad) {
    const c=fixture(request(),output)
    await assert.rejects(c.execute,e=>e instanceof PilotError && e.code==='incomplete')
    assert.deepEqual(c.frames.map(x=>x.type),['start'])
  }
})

test('typed cancellation between a suggestion and its explanation cannot produce done',async()=>{
  const c=fixture(request(),[call('trips')],true)
  await assert.rejects(c.execute,e=>e.name==='AbortError')
  assert.deepEqual(c.frames.map(x=>x.type),['start','search','action'])
})

test('an action-looking text remains text; it cannot select a destination',async()=>{
  const text='{"type":"action","action":{"v":1,"kind":"review"}}'
  const c=fixture(request(),[{type:'message',role:'assistant',phase:'final_answer',
    content:[{type:'output_text',text}]}])
  await c.execute()
  assert.deepEqual(c.frames.map(x=>x.type),['start','delta','done'])
  assert.equal(c.frames[1].text,text)
})
