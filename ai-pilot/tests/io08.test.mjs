import test from 'node:test'
import assert from 'node:assert/strict'
import {boundedBytes,privateJSON} from '../io.mjs'

const url='https://kepler-internal.invalid/inventory/v1'
const json={'content-type':'application/json; charset=utf-8'}
const setup=(fetch,maxBytes=8192,ms=500)=>{
  const controller=new AbortController()
  const run=()=>privateJSON({fetch},url,{redirect:'manual'},controller.signal,ms,maxBytes)
  return {run,controller}
}

test('08 · private requests handle split UTF-8 and reject malformed payloads, untrusted types or excess bytes',async()=>{
  const data={name:'Зияра',value:1}
  const bytes=new TextEncoder().encode(JSON.stringify(data))
  const stream=()=>new ReadableStream({start(s){
    for(const byte of bytes) s.enqueue(Uint8Array.of(byte))
    s.close()
  }})
  const read=()=>new Response(stream(),{headers:json})
  assert.deepEqual(await setup(read,bytes.length).run(),{ok:true,value:data})
  await assert.rejects(setup(read,bytes.length-1).run())
  for (const response of [
    new Response(stream(),{headers:{...json,'content-length':'1000000'}}),
    new Response(stream(),{headers:{'content-type':'application/jsons'}}),
    new Response(Uint8Array.of(34,255,34),{headers:json}),
    new Response('{"pending":',{headers:json})]) {
    await assert.rejects(setup(()=>response).run())
  }
})

test('08 · interrupted JSON is never returned even when a valid prefix is already buffered',
  {timeout:3000},async()=>{
  let stop,cancelled=false
  const reading=new Promise(r=>{stop=r})
  const response=new Response(new ReadableStream({
    start(s){s.enqueue(new TextEncoder().encode('{"ok":true}'))},
    pull(){stop()},
    cancel(){cancelled=true}
  }),{headers:json})
  const {run,controller}=setup(()=>response)
  const pending=run()
  await reading
  controller.abort()
  await assert.rejects(pending)
  assert.equal(cancelled,true)
  const abandoned=new Response('private')
  await assert.rejects(boundedBytes(abandoned,controller.signal,2048))
  assert.equal(abandoned.bodyUsed,true)
})

test('08 · private deadline frees waiting headers and discards a late response exactly once',
  {timeout:3000},async()=>{
  let send,cancellations=0,seen
  const waiting=new Promise(r=>{send=r})
  const {run}=setup(req=>{seen=req.signal;return waiting},8192,25)
  await assert.rejects(run())
  assert.equal(seen.aborted,true)
  send(new Response(new ReadableStream({cancel(){cancellations++}}),{headers:json}))
  await new Promise(r=>setImmediate(r))
  assert.equal(cancellations,1)
})
