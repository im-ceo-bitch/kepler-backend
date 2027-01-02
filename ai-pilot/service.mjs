import {generationUsage,reserveGeneration,coolDown} from './budget.mjs'
import {boundedBytes,discardResponse,fetchHeaders,untilAbort,withDeadline} from './io.mjs'
import {privateConversation} from './companion.mjs'
import {bookingOperation,pilotSubject} from './travel/checkout.mjs'
import {remember,selectDraft} from './travel/drafts.mjs'
import {parseContext, draft} from './travel/intent.mjs'
import {digest,random} from './owner/auth.mjs'
import {perform,PilotError} from './responses.mjs'

const safeHeaders={'Cache-Control':'private, no-store','X-Content-Type-Options':'nosniff',
  'Referrer-Policy':'no-referrer','Cross-Origin-Resource-Policy':'same-origin','Strict-Transport-Security':'max-age=31536000'}
const reply=(value,status=200)=>Response.json(value,{status,headers:safeHeaders})
const fail=(error,status)=>reply({error},status)
const encoder=new TextEncoder()
const bad=()=>new PilotError('invalid',400)
const sql=(env,query,...args)=>env.AI_DB.prepare(query).bind(...args)
const uuid=/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/
const letters='ABCDEFGHJKLMNPQRSTUVWXYZ23456789'

async function read(request,limit=512) {
  if (!/^application\/json(?:\s*;|$)/i.test(request.headers.get('content-type')||'')) throw bad()
  const reader=request.body?.getReader()
  if (!reader) throw bad()
  const decoder=new TextDecoder('utf-8',{fatal:true})
  let raw='',n=0
  try {
    while (true) {
      const {value,done}=await reader.read()
      if (done) return raw+decoder.decode()
      n+=value.byteLength
      if (n>limit) throw bad()
      raw+=decoder.decode(value,{stream:true})
    }
  } catch { await reader.cancel().catch(()=>{}); throw bad() }
}
function object(raw) {
  try { const o=JSON.parse(raw); if(o && typeof o==='object' && !Array.isArray(o)) return o } catch {}
  throw bad()
}

async function manage(request,env,owner,path) {
  if (request.method!=='POST'||request.headers.get('Origin')!==env.OWNER_ORIGIN||
      (request.headers.has('Sec-Fetch-Site') && request.headers.get('Sec-Fetch-Site')!=='same-origin')||
      !await owner.isOwner(request,env)) return fail('denied',403)
  if (Object.keys(object(await read(request))).length) throw bad()
  if (path==='/owner/unpair') {
    await env.AI_DB.prepare('DELETE FROM ai_devices').run()
    return reply({ok:true})
  }
  const code=Array.from(crypto.getRandomValues(new Uint8Array(12)),b=>letters[b%32]).join('')
  const digestCode=await digest(code)
  await env.AI_DB.batch([
    env.AI_DB.prepare('DELETE FROM ai_devices WHERE code_hash IS NOT NULL OR expires<=unixepoch()'),
    sql(env,'INSERT INTO ai_devices(id,code_hash,expires) VALUES(?,?,unixepoch()+600)',crypto.randomUUID(),digestCode)
  ])
  return reply({code:code.match(/.{4}/g).join('-'),expiresIn:600})
}

// Read-only diagnostic, never part of the device protocol. A receipt describes
// server completion, not client rendering, acknowledgement or content quality.
async function lastReceipt(request,env,owner,url) {
  const origin=request.headers.get('Origin'), site=request.headers.get('Sec-Fetch-Site')
  if (request.method!=='GET'||url.search||(origin && origin!==env.OWNER_ORIGIN)||
      (site && site!=='same-origin') || !await owner.isOwner(request,env)) return fail('denied',403)
  const active=await owner.getActiveProvider(env)
  if (!active) return reply({receipt:null})
  let receipt
  try {
    receipt=await sql(env,`SELECT a.model AS model,r.revision AS revision,a.cards AS cards,
      a.first_text_ms AS firstTextMs,r.elapsed_ms AS elapsedMs,
      substr(r.id,-8) AS runSuffix,a.completed_at AS completedAt
      FROM ai_receipts a JOIN ai_runs r ON r.id=a.run JOIN ai_devices d ON d.id=r.device
      WHERE r.state='complete' AND r.mode='chat' AND r.revision=? AND a.model=?
        AND d.expires>unixepoch() AND d.token_hash IS NOT NULL
        AND r.elapsed_ms>=a.first_text_ms
      ORDER BY a.completed_at DESC,a.rowid DESC LIMIT 1`,active.revision,active.model).first()
  } catch (e) {
    if (/no such table: (?:main\.)?ai_receipts\b/i.test(e?.message)) return reply({receipt:null})
    throw e
  }
  if (!receipt || !await owner.isRevisionActive(env,receipt.revision)) return reply({receipt:null})
  return reply({receipt})
}

async function pair(request,env) {
  const body=object(await read(request))
  if (typeof body.code!=='string'||Object.keys(body).length!==1) throw bad()
  const code=body.code.toUpperCase().replace(/[- ]/g,'')
  if (!/^[A-HJ-NP-Z2-9]{12}$/.test(code)) return fail('invalid_code',401)
  const token=random()
  const grant=await sql(env,`UPDATE ai_devices SET token_hash=?,code_hash=NULL,expires=unixepoch()+14400
    WHERE code_hash=? AND expires>unixepoch() RETURNING expires`,await digest(token),await digest(code)).first()
  return grant?reply({token,expiresAt:grant.expires}):fail('invalid_code',401)
}

function stream(request,env,ctx,deps,device,turn,provider) {
  const start=Date.now(), abort=new AbortController(), signal=abort.signal
  const stop=code=>{ if(!signal.aborted) abort.abort(new PilotError(code)) }
  const disconnected=()=>stop('cancelled')
  const machine=new deps.Events(turn.runId)
  if (turn.travel?.render === 1 && turn.travel?.controls === 1 && !turn.travel?.query) machine.enable_controls()
  const body=new ReadableStream({
    start(controller) {
      request.signal.addEventListener('abort',disconnected,{once:true})
      if(request.signal.aborted) disconnected()
      const timeout=setTimeout(()=>stop('timeout'),55000)
      const check=async()=>{
        signal.throwIfAborted()
        const active=await sql(env,`SELECT r.state FROM ai_runs r JOIN ai_devices d ON r.device=d.id
          WHERE d.id=? AND r.id=? AND d.expires>unixepoch()`,device.id,turn.runId).first()
        if (active?.state!=='running') stop('cancelled')
        if (!signal.aborted && provider && !await deps.owner.isRevisionActive(env,provider.revision)) stop('provider_off')
        signal.throwIfAborted()
      }
      // Every provider call has its own reservation, including the second
      // call after hotel lookup. Local catalogue and booking operations bypass it.
      const inference=async(url,options)=>{
        signal.throwIfAborted()
        if (!await reserveGeneration(env)) throw new PilotError('limit',429)
        // The device or provider can be revoked while waiting for D1.
        await check()
        signal.throwIfAborted()
        const dispatch=deps.inference
        const result=await dispatch(url,options)
        if ([401,403,404].includes(result.status)) {
          discardResponse(result)
          await deps.owner.pauseDeniedRevision(env,provider.revision)
          throw new PilotError('provider_off',503)
        }
        if (result.status===429) {
          discardResponse(result)
          await coolDown(env,result.headers.get('retry-after'))
          throw new PilotError('limit',429)
        }
        return result
      }
      let busy=false
      const timer=setInterval(async()=>{
        if (busy||signal.aborted) return
        busy=true
        try { await check() } catch { stop('unavailable') } finally { busy=false }
      },3000)
      let cards=0, firstTextMs=null
      const elapsed=()=>Math.max(0,Date.now()-start)
      const emit=event=>{
        if (event.type!=='error') signal.throwIfAborted()
        const line=machine.push(JSON.stringify(event))
        if (!line) throw new PilotError('incomplete')
        controller.enqueue(encoder.encode(line+'\n'))
        if (event.type==='hotels') cards=event.hotels.length
        if (event.type==='delta' && firstTextMs===null && event.text.trim()) firstTextMs=elapsed()
      }
      const settle=state=>sql(env,`UPDATE ai_runs SET state=?,elapsed_ms=?
        WHERE id=? AND device=? AND state='running' RETURNING id`,
        state,elapsed(),turn.runId,device.id).first()
      const job=(async()=>{
        let state='complete'
        try {
          emit({type:'start'})
          await untilAbort(signal,async()=>{
            await perform({...deps,turn,provider,signal,env,emit,check,inference,
              remember:travel=>remember(env,device.id,turn,travel)})
            await check()
          })
          clearInterval(timer)
          if (!await settle('complete')) throw new PilotError('cancelled')
          emit({type:'done'})
          if (provider && turn.mode==='chat' && cards>0 && firstTextMs!==null) {
            // The optional migration can be applied after the edge upgrade.
            // A diagnostic write failure can never downgrade a delivered answer.
            try {
              await sql(env,`INSERT INTO ai_receipts(run,model,cards,first_text_ms,completed_at)
                SELECT id,?,?,?,unixepoch() FROM ai_runs WHERE id=? AND device=? AND state='complete'
                AND mode='chat' AND revision=?`,
                provider.model,cards,firstTextMs,turn.runId,device.id,provider.revision).run()
            } catch { /* An older pilot schema still supports conversations. */ }
          }
        } catch (err) {
          const e=signal.aborted?signal.reason:err
          state=e instanceof PilotError?e.code:'unavailable'
          clearInterval(timer)
          try { await settle(state) } catch {}
          try { emit({type:'error',code:state}) } catch {}
        } finally {
          clearTimeout(timeout);clearInterval(timer)
          request.signal.removeEventListener('abort',disconnected)
          machine.free()
          try { controller.close() } catch {}
        }
      })()
      ctx.waitUntil(job.catch(()=>{}))
    },
    cancel:disconnected
  })
  return new Response(body,{headers:{...safeHeaders,'Content-Type':'application/x-ndjson; charset=utf-8'}})
}

// Shared predicate for preflight and atomic dispatch. An active stream is
// checked separately at dispatch so that a voice interruption remains possible.
const deviceCapacity=`(SELECT COUNT(*) FROM ai_runs WHERE device=d.id AND started>unixepoch()-60)<8
        AND (SELECT COUNT(*) FROM ai_runs WHERE device=d.id)<80`

// A capability snapshot may start a microphone session on iOS. Fail closed
// during a cooldown or quota outage, without consuming a generation slot.
// Dispatch still needs the independent atomic reservation and liveness check.
async function availableRevision(env,owner,device,enabled=true) {
  const provider=enabled?await owner.getActiveProvider(env):null
  let revision=null
  if(Number.isSafeInteger(provider?.revision) && provider.revision>0) {
    const usage=await generationUsage(env)
    if(usage && !usage.retryAt && usage.used<usage.limit &&
       await owner.isRevisionActive(env,provider.revision)) revision=provider.revision
  }
  const bound=await sql(env,`SELECT (${deviceCapacity}) AS ready FROM ai_devices d
    WHERE d.id=? AND d.expires>unixepoch() AND d.token_hash IS NOT NULL`,device.id).first()
  if(!bound) throw new PilotError('unpaired',401)
  return bound.ready===1?revision:null
}

async function activeDevice(request,env,header) {
  const token=/^Bearer ([a-zA-Z0-9_-]{43})$/.exec(request.headers.get(header)||'')?.[1]
  return token && await sql(env,'SELECT id FROM ai_devices WHERE token_hash=? AND expires>unixepoch()',await digest(token)).first()
}

// Only the gateway is eligible for a device-facing route. The Rust Kepler
// Worker remains private. Neither a pilot grant nor browser cookies reach it.
async function deviceRead(request,env,url) {
  if (request.method!=='GET'||url.username||url.password||url.hash||request.url.length>8192||
      !url.pathname.startsWith('/api/')||request.headers.get('x-iumrah-client')!=='ios-rust-2.1'||
      ['origin','sec-fetch-site','authorization','cookie','x-family-session'].some(k=>request.headers.has(k)))
    return fail('missing',404)
  const device=await activeDevice(request,env,'x-iumrah-pilot')
  if (!device) return fail('unpaired',401)
  const headers=new Headers({'X-Iumrah-Client':'ios-rust-2.1'})
  if(request.headers.has('x-booking-token')) {
    const value=request.headers.get('x-booking-token')
    if(!/^[a-zA-Z0-9_-]{43}$/.test(value)) return fail('denied',403)
    headers.set('X-Booking-Token',value)
    if(env.PILOT_BOOKING_MODE==='sandbox-v1') headers.set('X-Pilot-Subject',await pilotSubject(device.id))
  }
  const guest=headers.has('x-booking-token')
  if (guest && !/^\/api\/(?:bookings\/[^/]+|catalog\/hotels\/client\/(?:trips\/[^/]+(?:\/itinerary)?|chats\/[^/]+\/messages))$/.test(url.pathname))
    return fail('denied',403)
  const load=async signal=>{
    const result=await fetchHeaders(signal,()=>env.KEPLER.fetch(new Request(url.href,{headers,redirect:'manual',signal})))
    if (result.redirected || result.status>=300 && result.status<400 ||
        (result.ok && result.headers.get('x-iumrah-api')!=='ios-rust-2.1')) {
      discardResponse(result)
      return fail('unavailable',502)
    }
    const output=new Headers(safeHeaders)
    for(const name of ['content-type','x-iumrah-api','x-robots-tag'])
      if(result.headers.has(name)) output.set(name,result.headers.get(name))
    if (!guest) return new Response(result.body,{status:result.status,headers:output})
    // Hold the guest payload until both the body and a fresh proof of pairing
    // are present. A response in flight at unpair must not unlock a trip.
    const body=result.body?await boundedBytes(result,signal,2*1024*1024):null
    const current=await activeDevice(request,env,'x-iumrah-pilot')
    if (current?.id!==device.id) return fail('unpaired',401)
    signal.throwIfAborted()
    return new Response(body,{status:result.status,headers:output})
  }
  return guest?withDeadline(request.signal,12000,load):load(request.signal)
}

export function makeService(deps) {
  return async function service(request,env,ctx) {
    try {
      const url=new URL(request.url),path=url.pathname
      if (url.protocol!=='https:' || env.OWNER_ORIGIN===env.PILOT_ORIGIN) return fail('denied',403)
      if (url.origin===env.OWNER_ORIGIN) {
        if (path==='/owner/receipt') return await lastReceipt(request,env,deps.owner,url)
        if (['/owner/pair','/owner/unpair'].includes(path)) return await manage(request,env,deps.owner,path)
        return await deps.owner.handleOwner(request,env,ctx)
      }
      if (url.origin==='https://'+env.KEPLER_HOST && url.origin!==env.PILOT_ORIGIN)
        return await deviceRead(request,env,url)
      if (url.origin!==env.PILOT_ORIGIN || request.method!=='POST' || url.search || request.headers.has('Origin') ||
          !['/v1/pair','/v1/session','/v1/voice/session','/v1/voice/turn','/v1/leave','/v1/turn','/v1/cancel','/v1/travel/select',
            '/v1/booking/prepare','/v1/booking/commit','/v1/booking/cancel','/v1/booking/status','/v1/booking/list'].includes(path)) return fail('missing',404)
      if (['cookie','sec-fetch-site','x-iumrah-pilot','x-booking-token','x-family-session'].some(k=>request.headers.has(k)))
        return fail('missing',404)
      if (path==='/v1/pair') return await pair(request,env)
      const device=await activeDevice(request,env,'authorization')
      if (!device) return fail('unpaired',401)
      // An approved text grant conveys no audio or Realtime entitlement.
      // A separate owner opt-in permits only text produced on the device.
      const voiceTurn=path==='/v1/voice/turn'
      const voiceEnabled=env.PILOT_VOICE_MODE==='device-text-v1'
      if(path==='/v1/voice/session'){
        const hello=object(await read(request,64))
        if(hello.v!==1 || Object.keys(hello).length!==1) throw bad()
        const revision=await availableRevision(env,deps.owner,device,voiceEnabled)
        const ok=revision!==null
        return reply({v:1,transport:ok?'device-text-v1':'off',realtime:false,
          revision,reason:ok?null:(voiceEnabled?'provider_off':'disabled')})
      }
      if(voiceTurn && !voiceEnabled) return fail('voice_off',503)
      if(!voiceTurn && request.headers.has('X-Iumrah-Voice-Revision')) throw bad()
      if(path.startsWith('/v1/booking/')){
        const body=object(await read(request,8192))
        return reply(await bookingOperation(path.slice('/v1/booking/'.length),env,device,body,request,deps))
      }
      if (path==='/v1/travel/select') {
        const body=object(await read(request,8192))
        return reply(await selectDraft(env,device.id,body,request,deps))
      }
      if (path==='/v1/session') {
        if (Object.keys(object(await read(request))).length) throw bad()
        return reply({modelReady:(await availableRevision(env,deps.owner,device))!==null})
      }
      if (path==='/v1/leave') {
        await sql(env,'DELETE FROM ai_devices WHERE id=?',device.id).run()
        return reply({ok:true})
      }
      if (path==='/v1/cancel') {
        const {runId}=object(await read(request))
        if (typeof runId!=='string'||!uuid.test(runId)) throw bad()
        await sql(env,"UPDATE ai_runs SET state='cancelled' WHERE id=? AND device=? AND state='running'",runId,device.id).run()
        return reply({ok:true})
      }
      const turn=object(deps.validate(await read(request,32768)))
      const manual=turn.travel?.query
      if(turn.travel) {
        try {
          const prior=parseContext(turn.travel.context)
          if(manual) draft(prior,manual,true,Date.now())
        } catch { throw bad() }
      }
      // A paired, explicitly submitted form calls the domain service directly.
      // Only a free-form conversation can consume a provider grant.
      const needsModel=turn.mode==='chat'&&!manual
      if(voiceTurn && !needsModel) throw bad()
      if(needsModel && privateConversation(turn)) return fail('private_input',400)
      const provider=needsModel?await deps.owner.getActiveProvider(env):null
      if (needsModel&&!provider) return fail('provider_off',503)
      if(voiceTurn && (!Number.isSafeInteger(provider.revision) || provider.revision<1 ||
          request.headers.get('X-Iumrah-Voice-Revision')!==String(provider.revision)))
        return fail('voice_changed',409)
      // Reservation is atomic. Expired streams never block a new session indefinitely.
      const ticket=await sql(env,`INSERT OR IGNORE INTO ai_runs(id,device,started,mode,revision,state)
        SELECT ?,id,unixepoch(),?,?,'running' FROM ai_devices d WHERE id=? AND expires>unixepoch()
        AND ${deviceCapacity}
        AND NOT EXISTS(SELECT 1 FROM ai_runs WHERE device=d.id AND state='running' AND started>unixepoch()-65)
        RETURNING id`,turn.runId,turn.mode,provider?.revision??null,device.id).first()
      if (!ticket) return fail('limit',429)
      return stream(request,env,ctx,deps,device,turn,provider)
    } catch (e) { return e instanceof PilotError?fail(e.code,e.status):fail('unavailable',503) }
  }
}
