// Exercises the shipped first-party script with a deterministic DOM and API.
// No network, browser storage, timing sleeps or external dependencies.
import {test} from 'node:test'
import assert from 'node:assert/strict'
import {runInNewContext} from 'node:vm'
import {renderConsole} from './page.mjs'

const settle = ()=>new Promise(resolve=>setImmediate(resolve))
async function harness() {
  const html=await renderConsole({}).text()
  const script=html.match(/<script nonce="[^"]+">([\s\S]+)<\/script>/)[1]
  const elements=Object.fromEntries([...html.matchAll(/<[^>]+ id="([^"]+)"[^>]*>/g)].map(([tag,id])=>[id,{
    dataset:{},hidden:tag.includes(' hidden'),textContent:'',value:'',options:[],showModal(){this.open=true},close(){this.open=false},
    replaceChildren(){this.value='';this.options=[]},add(option){this.options.push(option);this.value ||= option.value}
  }]))
  const document={getElementById:id=>elements[id],querySelectorAll:()=>Object.values(elements)}
  const api={calls:[],now:Date.now(),state:{configured:false,connected:false,stored:false,enabled:false,models:[],revision:1}}
  const handlers={}
  const fetch=async(url,options)=>{
    const action=url.split('/').pop()
    const body=options.body && JSON.parse(options.body)
    api.calls.push([action,body])
    if (action==='status') return Response.json(api.state)
    if (action==='inventory') return api.inventory??Response.json({Makkah:'available',Madinah:'unavailable'})
    if (action==='receipt') return api.delayed??Response.json({receipt:api.receipt??null})
    if (action==='pair') return Response.json({code:'ABCD-EFGH-JKLM',expiresIn:600})
    if (action==='verify') Object.assign(api.state,{verified:api.now/1000,model:body.model})
    if (action==='resume') api.state.enabled=true
    if (action==='pause') api.state.enabled=false
    if (action==='disconnect') Object.assign(api.state,{stored:false,connected:false,enabled:false,models:[]})
    return Response.json({ok:true})
  }
  runInNewContext(script,{document,fetch,location:{search:''},URLSearchParams,AbortSignal,
    Date:class extends Date {static now(){return api.now}},
    Option:class{constructor(label,value){this.label=label;this.value=value}},
    addEventListener:(event,callback)=>handlers[event]=callback,
    setTimeout(){},clearTimeout(){},setInterval:cb=>handlers.tick=cb,clearInterval(){}})
  await settle()
  const click=async id=>{
    assert.equal(elements[id].disabled,false)
    assert.equal(elements[id].hidden,false)
    await elements[id].onclick()
    await settle()
  }
  return {api,handlers,e:elements,click}
}

test('console offers pairing independently, expires codes locally and confirms unpair',async()=>{
  const {api,handlers,e,click}=await harness()
  assert.equal(e.signin.hidden,true)
  assert.equal(e.locked.hidden,false)
  await click('pair')
  assert.deepEqual(api.calls.at(-1),['pair',{}])
  assert.equal(e.code.textContent,'ABCD-EFGH-JKLM')
  assert.match(e.expiry.textContent,/10:00/)
  api.now+=600001
  handlers.tick()
  assert.equal(e.code.textContent,'')
  await click('pair')
  await click('unpair')
  assert.equal(e.confirm.open,true)
  await click('cancel')
  assert.equal(api.calls.at(-1)[0],'pair')
  await click('unpair')
  await click('accept')
  assert.deepEqual(api.calls.at(-1),['unpair',{}])
  assert.equal(e.code.textContent,'')
  await click('pair')
  handlers.pagehide()
  assert.equal(e.code.textContent,'')
})

test('console selects a listed model, verifies, activates, pauses and disconnects',async()=>{
  const {api,e,click}=await harness()
  Object.assign(api.state,{configured:true})
  await click('refresh')
  assert.equal(e.signin.hidden,false)
  Object.assign(api.state,{connected:true,stored:true,expires:api.now/1000+1800,
    models:[{id:'first',label:'One'},{id:'second',label:'Two'}]})
  await click('refresh')
  e.model.value='second'
  e.model.onchange()
  assert.equal(e.resume.hidden,true)
  await click('verify')
  assert.deepEqual(api.calls.at(-2),['verify',{revision:1,model:'second'}])
  assert.equal(e.model.value,'second')
  await click('resume')
  assert.equal(e.model.disabled,true)
  assert.equal(e.badge.dataset.on,'true')
  await click('pause')
  assert.equal(e.model.disabled,false)
  assert.equal(e.badge.dataset.on,'false')
  await click('disconnect')
  await click('accept')
  assert.equal(e.signin.hidden,false)
  assert.equal(e.selection.hidden,true)
  assert.match(e.message.textContent,/не подтверждён/)
})

test('owner diagnostic is opt-in, scoped to the active revision and cleared on pause or unpair',async()=>{
  const {api,e,click}=await harness()
  assert.equal(e.receiptPanel.hidden,true)
  Object.assign(api.state,{configured:true,stored:true,connected:true,enabled:true,verified:api.now/1000,
    expires:api.now/1000+1800,models:[{id:'approved',label:'Pilot'}],model:'approved',revision:11})
  await click('refresh')
  assert.equal(e.receiptPanel.hidden,false)
  assert.equal(api.calls.some(([action])=>action==='receipt'),false)
  e.receiptPanel.open=true
  await e.receiptPanel.ontoggle()
  assert.match(e.receiptStatus.textContent,/Нет подтверждённого/)
  api.receipt={model:'approved',revision:11,cards:3,firstTextMs:32,elapsedMs:501,runSuffix:'deadbeef',completedAt:Math.floor(api.now/1000)}
  await click('receiptRefresh')
  assert.equal(e.receiptFacts.hidden,false)
  assert.equal(e.receiptModel.textContent,'approved')
  assert.equal(e.receiptCards.textContent,'3')
  assert.equal(e.receiptFirst.textContent,'32 мс')
  assert.equal(e.receiptElapsed.textContent,'501 мс')
  assert.equal(e.receiptRun.textContent,'…deadbeef')
  api.receipt.revision=12
  await click('receiptRefresh')
  assert.equal(e.receiptFacts.hidden,true)
  assert.equal(e.receiptRun.textContent,'')
  assert.match(e.receiptStatus.textContent,/изменились/)
  api.receipt.revision=11
  await click('receiptRefresh')
  await click('unpair')
  await click('accept')
  assert.equal(e.receiptPanel.open,false)
  assert.equal(e.receiptRun.textContent,'')
  await click('pause')
  assert.equal(e.receiptPanel.hidden,true)
})

test('late owner receipt cannot restore content after closing diagnostic',async()=>{
  const {api,e,click}=await harness()
  Object.assign(api.state,{configured:true,connected:true,stored:true,enabled:true,model:'approved',models:[],verified:api.now/1000})
  await click('refresh')
  let finish
  api.delayed=new Promise(resolve=>{finish=resolve})
  e.receiptPanel.open=true
  const pending=e.receiptPanel.ontoggle()
  e.receiptPanel.open=false
  e.receiptPanel.ontoggle()
  finish(Response.json({receipt:{model:'approved',revision:1,cards:3,runSuffix:'deadbeef'}}))
  await pending
  assert.equal(e.receiptFacts.hidden,true)
  assert.equal(e.receiptRun.textContent,'')
})

test('owner sees UTC allowance and can still pause while calls are blocked',async()=>{
  const {api,e,click}=await harness()
  Object.assign(api.state,{configured:true,stored:true,connected:true,enabled:true,verified:api.now/1000,
    expires:api.now/1000+1800,models:[{id:'approved',label:'Pilot'}],model:'approved',revision:11,
    usage:{limit:5,used:5,retryAt:null}})
  await click('refresh')
  assert.match(e.budget.textContent,/5 из 5/)
  assert.match(e.budget.textContent,/00:00 UTC/)
  assert.equal(e.badge.dataset.on,'false')
  await click('pause')
  assert.equal(e.resume.disabled,true)
  api.state.usage=null
  await click('refresh')
  assert.match(e.budget.textContent,/счётчика/)
  assert.equal(e.resume.disabled,true)
  api.state.usage={limit:5,used:0,retryAt:api.now/1000+15}
  await click('refresh')
  assert.match(e.budget.textContent,/пауза до/)
  assert.equal(e.resume.disabled,true)
  api.state.usage.retryAt=null
  await click('refresh')
  assert.equal(e.resume.disabled,false)
})

test('09 pilot preflight distinguishes configuration, blocked generation and unavailable logs',async()=>{
  const {e,api,click}=await harness()
  assert.ok(e.dress.hidden)
  api.state.pilot={bound:true,booking:true,deviceSpeech:true,recent:{total:4,completed:3,cancelled:0,pending:0,failed:1}}
  await click('refresh')
  assert.equal(e.dress.hidden,false)
  assert.match(e.accessMode.textContent,/требует доступной модели/)
  assert.match(e.recent.textContent,/ошибок 1/)
  api.state.pilot.recent=null
  api.state.pilot.bound=false
  await click('refresh')
  assert.match(e.channels.textContent,/не подключён/)
  assert.match(e.recent.textContent,/недоступен/)
})

test('catalogue is manually checked per city and refresh drops stale diagnostics',async()=>{
  const {api,e,click}=await harness()
  Object.assign(api.state,{pilot:{bound:true,booking:false,deviceSpeech:false}})
  await click('refresh')
  assert.ok(!api.calls.some(c=>c[0]==='inventory'))
  await click('inventory')
  assert.match(e.inventoryStatus.textContent,/Мекка — есть карточки.*Медина — нет доступа/)
  let finish
  api.inventory=new Promise(r=>{finish=r})
  const inFlight=e.inventory.onclick()
  assert.equal(e.inventory.disabled,true)
  assert.equal(e.refresh.disabled,false)
  await click('refresh')
  finish(Response.json({Makkah:'available',Madinah:'available'}))
  await inFlight
  assert.match(e.inventoryStatus.textContent,/ещё не проверена/)
})
