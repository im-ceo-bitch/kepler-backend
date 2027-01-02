// Execute the shipped console with a delayed local NDJSON producer, no network.
import {test} from 'node:test'
import assert from 'node:assert/strict'
import {runInNewContext} from 'node:vm'
import {renderConsole} from './page.mjs'

const settle=()=>new Promise(resolve=>setImmediate(resolve))
const bytes=text=>new TextEncoder().encode(text)
async function consoleFixture(overrides={}) {
  const html=await renderConsole({},true).text()
  const script=html.match(/<script nonce="[^"]+">([\s\S]+)<\/script>/)[1]
  const elements=Object.fromEntries([...html.matchAll(/<[^>]+ id="([^"]+)"[^>]*>/g)].map(([tag,id])=>[id,{
    dataset:{},hidden:tag.includes(' hidden'),textContent:'',value:'',replaceChildren(){},add(){}
  }]))
  const document={getElementById:id=>elements[id],querySelectorAll:()=>Object.values(elements)}
  const state={configured:true,connected:true,stored:true,revision:13,model:'test',models:[{id:'test',label:'Test'}],
    verified:Date.now()/1000,expires:Date.now()/1000+3600,enabled:true,pilot:{bound:true,ownerOnly:true},
    usage:{limit:12,used:3},...overrides}
  const calls=[],handlers={},streams=[]
  async function fetch(url,options) {
    calls.push({url,...options,body:options.body && JSON.parse(options.body)})
    if (url==='/owner/status') return Response.json(state)
    if (url==='/owner/question') return new Response(new ReadableStream({start(stream){streams.push(stream)}}))
    if (url==='/owner/pause') state.enabled=false
    return Response.json({ok:true})
  }
  runInNewContext(script,{document,fetch,location:{search:'',replace(){}},URLSearchParams,AbortSignal,AbortController,
    crypto,TextDecoder,Option:class{},addEventListener:(type,handler)=>handlers[type]=handler,
    setTimeout(){},clearTimeout(){},setInterval(){},clearInterval(){}})
  assert.ok(elements.devices.hidden && elements.unpairBox.hidden && elements.receiptPanel.hidden)
  await settle()
  return {e:elements,calls,handlers,streams}
}

test('explicit owner question only, split UTF-8 and untrusted text rendered literally',async()=>{
  const {e,calls,streams}=await consoleFixture()
  assert.ok(e.devices.hidden && e.unpairBox.hidden && e.deviceLog.hidden && e.receiptPanel.hidden)
  assert.ok(!e.inventory.hidden && !e.askBox.hidden && !e.ownerCheck.hidden)
  assert.match(e.budget.textContent,/На момент обновления/)
  assert.equal(e.resume.textContent,'Включить проверку')
  e.prompt.value='a'.repeat(1201)
  await e.ask.onclick()
  e.prompt.value='  Какая погода?  '
  e.prompt.oninput()
  assert.deepEqual(calls.map(c=>c.url),['/owner/status'])
  const run=e.ask.onclick()
  await e.ask.onclick()
  assert.equal(calls.length,2)
  const request=calls[1]
  assert.equal(request.url,'/owner/question')
  assert.equal(request.method,'POST')
  assert.equal(request.credentials,'same-origin')
  assert.equal(request.headers['Content-Type'],'application/json')
  assert.match(request.body.runId,/^[0-9a-f-]{36}$/)
  assert.deepEqual(request.body,{revision:13,text:'Какая погода?',runId:request.body.runId})
  const chunk=bytes('{"type":"delta","text":"День"}\n')
  for(const byte of chunk) streams[0].enqueue(Uint8Array.of(byte))
  await settle()
  assert.equal(e.answer.textContent,'День')
  streams[0].enqueue(bytes('{"type":"delta","text":" <img src=x>"}\n{"type":"done"}'))
  streams[0].close()
  await run
  assert.equal(e.answer.textContent,'День <img src=x>')
  assert.equal(e.answer.innerHTML,undefined)
  assert.equal(e.questionStatus.textContent,'Ответ получен')
  e.erase.onclick()
  assert.equal(e.prompt.value+e.answer.textContent,'')
  assert.equal(calls.length,2)
})

test('disabled, unverified, limited or device pilot cannot send owner questions',async()=>{
  for(const mode of [{enabled:false},{verified:null},{usage:null},{usage:{used:1,limit:1}},{pilot:{bound:true}}]) {
    const {e,calls}=await consoleFixture(mode)
    e.prompt.value='Тест'
    await e.ask.onclick()
    assert.deepEqual(calls.map(c=>c.url),['/owner/status'])
  }
})

test('stop, pause, logout and pagehide abort, clear and suppress late output',async()=>{
  for(const action of ['stop','pause','logout','pagehide']) {
    const {e,calls,handlers,streams}=await consoleFixture()
    e.prompt.value='Тест'
    const run=e.ask.onclick()
    streams[0].enqueue(bytes('{"type":"delta","text":"Начало"}\n'))
    await settle()
    assert.equal(e.answer.textContent,'Начало')
    if(action==='pagehide') handlers.pagehide()
    else await e[action].onclick()
    assert.equal(calls[1].signal.aborted,true)
    assert.equal(calls[2].url,'/owner/stop')
    assert.deepEqual(calls[2].body,{runId:calls[1].body.runId})
    streams[0].enqueue(bytes('{"type":"delta","text":"Поздно"}\n{"type":"done"}\n'))
    streams[0].close()
    await run
    assert.equal(e.prompt.value+e.answer.textContent+e.questionStatus.textContent,'')
  }
})

test('provider error and missing terminal event erase partial text and request stop',async()=>{
  for(const tail of ['', '{"type":"error","code":"private_input"}\n']) {
    const {e,calls,streams}=await consoleFixture()
    e.prompt.value='Тест'
    const run=e.ask.onclick()
    streams[0].enqueue(bytes('{"type":"delta","text":"Фрагмент"}\n'+tail))
    streams[0].close()
    await run
    assert.equal(e.questionStatus.dataset.error,'true')
    assert.equal(e.prompt.value+e.answer.textContent,'')
    assert.equal(calls[2].url,'/owner/stop')
  }
})
