// A private check of the selected plan. No mobile credentials, browser token
// exchange, durable transcript, background generation, booking or payment.
import {perform, PilotError} from '../responses.mjs'
import {privateConversation} from '../companion.mjs'
import {isOwner} from './auth.mjs'
import {reserveGeneration,coolDown} from '../budget.mjs'
import {searchHotels} from '../hotels.mjs'
import {discardResponse,untilAbort} from '../io.mjs'

const uuid=/^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/
const enc=new TextEncoder()
export async function question({request,env,ctx,data,stop,owner,headers,fail}) {
  const id=data?.runId
  if(typeof id!=='string'||!uuid.test(id))return fail('invalid_request',400)
  const sql=(q,...args)=>env.AI_DB.prepare(q).bind(...args)
  const finish=()=>sql('UPDATE owner_questions SET running=0 WHERE id=? AND running=1 RETURNING id',id).first()
  if(stop) {
    if(Object.keys(data).length!==1)return fail('invalid_request',400)
    await finish()
    return Response.json({ok:true},{headers})
  }
  if(Object.keys(data).length!==3 || !Number.isSafeInteger(data.revision) ||
    typeof data.text!=='string' || !data.text.trim() || data.text.length>1200 ||
    /[\x00-\x08\x0B\x0C\x0E-\x1F\x7F]/.test(data.text))return fail('invalid_request',400)
  const turn={mode:'chat',locale:'ru',messages:[{role:'user',text:data.text.trim()}]}
  if(privateConversation(turn))return fail('private_input',400)
  const provider=await owner.getActiveProvider(env)
  if(!provider)return fail('provider_off',409)
  if(provider.revision!==data.revision)return fail('stale',409)
  await env.AI_DB.prepare('DELETE FROM owner_questions WHERE started<=unixepoch()-900').run()
  const slot=await sql(`INSERT OR IGNORE INTO owner_questions(id,started,running)
    SELECT ?,unixepoch(),1 WHERE
    (SELECT count(*) FROM owner_questions WHERE started>unixepoch()-60)<8
    AND NOT EXISTS (SELECT 1 FROM owner_questions WHERE running=1 AND started>unixepoch()-65)
    RETURNING id`,id).first()
  if(!slot)return fail('limit',429)
  const abort=new AbortController(), signal=abort.signal
  const cancel=()=>abort.abort(new PilotError('cancelled'))
  const check=async()=>{
    signal.throwIfAborted()
    const active=await sql('SELECT id FROM owner_questions WHERE id=? AND running=1',id).first()
    if(!active || !await isOwner(request,env))throw new PilotError('cancelled')
    if(!await owner.isRevisionActive(env,provider.revision))throw new PilotError('provider_off')
    signal.throwIfAborted()
  }
  const inference=async(url,init)=>{
    await check()
    if(!await reserveGeneration(env))throw new PilotError('limit',429)
    await check()
    const response=await fetch(url,init)
    if([401,403,404].includes(response.status)){
      discardResponse(response)
      await owner.pauseDeniedRevision(env,provider.revision)
      throw new PilotError('provider_off')
    }
    if(response.status===429){
      discardResponse(response)
      await coolDown(env,response.headers.get('retry-after'))
      throw new PilotError('limit',429)
    }
    return response
  }
  const body=new ReadableStream({
    start(controller){
      request.signal.addEventListener('abort',cancel,{once:true})
      if(request.signal.aborted)cancel()
      const deadline=setTimeout(()=>abort.abort(new PilotError('timeout')),55000)
      let busy=false
      const interval=setInterval(async()=>{
        if(busy||signal.aborted)return
        busy=true
        try {await check()}catch{cancel()}finally{busy=false}
      },2500)
      const send=event=>controller.enqueue(enc.encode(JSON.stringify(event)+'\n'))
      const emit=e=>{
        signal.throwIfAborted()
        if(e.type==='delta')send({type:'delta',text:e.text})
      }
      const job=(async()=>{
        try{
          await untilAbort(signal,()=>perform({turn,provider,env,signal,check,emit,owner,searchHotels,inference}))
          await check()
          if(!await finish())throw new PilotError('cancelled')
          signal.throwIfAborted()
          send({type:'done'})
        }catch(err){
          const reason=signal.aborted?signal.reason:err
          try{await finish()}catch{}
          try{send({type:'error',code:reason instanceof PilotError?reason.code:'unavailable'})}catch{}
        }finally{
          clearTimeout(deadline)
          clearInterval(interval)
          request.signal.removeEventListener('abort',cancel)
          try{controller.close()}catch{}
        }
      })()
      ctx.waitUntil(job)
    },
    cancel
  })
  return new Response(body,{headers:{...headers,'Content-Type':'application/x-ndjson; charset=utf-8'}})
}
