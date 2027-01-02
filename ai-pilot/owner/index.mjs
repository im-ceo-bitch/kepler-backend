import {generationUsage,reserveGeneration,coolDown} from '../budget.mjs'
import { isOwner, now } from './auth.mjs'
import { settings, start, finish, clearCookie, catalogue, probe, readGrant, revoke } from './hosted.mjs'
import { renderConsole } from './page.mjs'

export { isOwner }

const headers = {
  'Cache-Control':'private, no-store',
  'Referrer-Policy':'no-referrer',
  'X-Content-Type-Options':'nosniff',
  'X-Frame-Options':'DENY',
  'Strict-Transport-Security':'max-age=31536000',
  'Cross-Origin-Resource-Policy':'same-origin',
  'Permissions-Policy':'camera=(), microphone=(), geolocation=()'
}
const json = (value,status=200,extra={}) => Response.json(value,{status,headers:{...headers,...extra}})
const fail = (error,status=400) => json({error},status)
const read = env => env.AI_DB.prepare('SELECT * FROM owner_config WHERE id=1').first()
const current = (row,cfg) => !!(cfg && row?.binding===cfg.binding && row.expires>now()+30)
const ready = (row,cfg) => !!(current(row,cfg) && row.enabled===1 && row.model && row.verified)

// Check the primary on each use. Never cache the grant, even within a Worker isolate.
export async function getActiveProvider(env) {
  try {
    const cfg = await settings(env)
    if (!cfg) return null
    const row = await read(env)
    if (!ready(row,cfg)) return null
    const accessToken = await readGrant(row,cfg)
    if (!current(row,cfg)) return null
    return {accessToken,model:row.model,revision:row.revision}
  } catch { return null }
}

export async function isRevisionActive(env,revision) {
  try {
    const cfg = await settings(env)
    if (!cfg || !Number.isSafeInteger(revision)) return false
    // Do not even load encrypted credentials for a liveness check.
    const row = await env.AI_DB.prepare(`SELECT binding,expires,enabled,verified,model FROM owner_config
      WHERE id=1 AND revision=? AND sealed IS NOT NULL`).bind(revision).first()
    return ready(row,cfg)
  } catch { return false }
}

// The caller always presents the last observed revision. A slow test, callback or
// other browser tab must never re-enable a connection that was since revoked.
async function change(env,row,fields,...values) {
  return env.AI_DB.prepare('UPDATE owner_config SET '+fields+',revision=revision+1 WHERE id=1 AND revision=? RETURNING revision')
    .bind(...values,row.revision).first()
}

async function status(env,row,cfg) {
  const connected = current(row,cfg) && !!row.sealed
  const result = {configured:!!cfg,stored:!!row.sealed,connected,revision:row.revision,
    expires:connected?row.expires:null,model:connected?row.model:null,verified:connected?row.verified:null,
    enabled:ready(row,cfg),models:[]}
  if (connected) {
    try {
      result.models = await catalogue(await readGrant(row,cfg))
    } catch (error) {
      if ([401,403].includes(error.cause)) {
        await change(env,row,'enabled=0,verified=NULL,expires=NULL,sealed=NULL,binding=NULL,model=NULL')
        return fail('reauthorize',409)
      }
      result.catalogueUnavailable = true
    }
    if (row.verified && !result.catalogueUnavailable && !result.models.some(m=>m.id===row.model)) {
      const next = await change(env,row,'enabled=0,verified=NULL,model=NULL')
      if (!next) return fail('stale',409)
      Object.assign(result,{enabled:false,verified:null,model:null,revision:next.revision,modelRemoved:true})
    }
  }
  result.usage=await generationUsage(env)
  // Configuration snapshot, never a promise of upstream availability. Reuse
  // the existing operational run records, no new identifiers or analytics.
  const bound=typeof env.KEPLER?.fetch==='function'
  const pilot={bound,booking:bound && env.PILOT_BOOKING_MODE==='sandbox-v1',
    deviceSpeech:env.PILOT_VOICE_MODE==='device-text-v1', recent:null}
  try {
    const snapshot=await env.AI_DB.prepare(`SELECT count(*) AS total,
      count(CASE WHEN state='complete' THEN 1 END) AS completed,
      count(CASE WHEN state='cancelled' THEN 1 END) AS cancelled,
      count(CASE WHEN state='running' THEN 1 END) AS pending
      FROM (SELECT state FROM ai_runs WHERE started BETWEEN unixepoch()-900 AND unixepoch()
        ORDER BY started DESC,rowid DESC LIMIT 50)`).first()
    if(snapshot) {
      const {total,completed,cancelled,pending}=snapshot
      const failed=total-completed-cancelled-pending
      if([total,completed,cancelled,pending,failed].every(n=>Number.isInteger(n)&&n>=0&&n<=50))
        pilot.recent={total,completed,cancelled,pending,failed}
    }
  } catch { /* Diagnostics must never disable Pause or Disconnect. */ }
  result.pilot=pilot
  return json(result)
}

async function input(request) {
  if (request.headers.get('Origin')!==new URL(request.url).origin ||
    (request.headers.has('Sec-Fetch-Site') && request.headers.get('Sec-Fetch-Site')!=='same-origin') ||
    !/^application\/json(?:\s*;|$)/i.test(request.headers.get('Content-Type')||'')) return null
  const reader = request.body?.getReader()
  if (!reader) return null
  let size=0, text=''
  const decoder = new TextDecoder()
  for (;;) {
    const {done,value} = await reader.read()
    if (done) break
    if ((size+=value.byteLength)>2048) { await reader.cancel(); return null }
    text+=decoder.decode(value,{stream:true})
  }
  try { return JSON.parse(text+decoder.decode()) } catch { return null }
}

async function update(env,row,cfg,action,data) {
  if (data.revision!==row.revision) return fail('stale',409)
  const changed = result => result ? json({ok:true,revision:result.revision}) : fail('stale',409)
  if (action==='disconnect') {
    const result = await change(env,row,'enabled=0,verified=NULL,expires=NULL,sealed=NULL,binding=NULL,model=NULL')
    if (!result) return fail('stale',409)
    await env.AI_DB.prepare('DELETE FROM owner_flow WHERE revision<=?').bind(row.revision).run()
    const revoked = !!cfg && !!row.sealed && await revoke(row,cfg)
    return json({ok:true,revoked})
  }
  if (action==='pause') return changed(await change(env,row,'enabled=0'))
  if (!cfg) return fail('not_configured',503)
  if (action==='connect') {
    if (row.sealed) return fail('disconnect_first',409)
    const {url,cookie} = await start(env,cfg,row.revision)
    return json({url},200,{'Set-Cookie':cookie})
  }
  if (!current(row,cfg) || !row.sealed) return fail('reauthorize',409)
  if (row.enabled) return fail('pause_first',409)
  if (action==='resume' && (!row.verified || !row.model)) return fail('not_verified',409)
  const model = action==='resume'?row.model:data.model
  try {
    const token = await readGrant(row,cfg)
    const available = await catalogue(token)
    if (!available.some(m=>m.id===model)) return fail('invalid_model',422)
    const currentRow=await read(env)
    if (row.revision!==currentRow?.revision) return fail('stale',409)
    if (!current(currentRow,cfg)) return fail('reauthorize',409)
    if (action==='verify') {
      let reserved
      try { reserved=await reserveGeneration(env) } catch { return fail('unavailable',503) }
      if (!reserved) return fail('limit',429)
      // A pause arriving during catalogue or quota I/O must win.
      if ((await read(env))?.revision!==row.revision) return fail('stale',409)
      try { await probe(token,model) }
      catch (error) {
        if (error.cause===429) await coolDown(env,error.retryAfter)
        throw error
      }
    } else {
      const usage=await generationUsage(env)
      if (!usage) return fail('unavailable',503)
      if (usage.retryAt || usage.used>=usage.limit) return fail('limit',429)
    }
  } catch (error) {
    // No accidental resume after a failed test or a provider authorization denial.
    if ([401,403].includes(error.cause)) {
      await change(env,row,'enabled=0,verified=NULL,expires=NULL,sealed=NULL,binding=NULL,model=NULL')
      return fail('reauthorize',409)
    }
    if (action==='verify') await change(env,row,'enabled=0,verified=NULL,model=NULL')
    return fail(error.cause===429?'limit':'provider_error',502)
  }
  if (!current(row,cfg)) return fail('reauthorize',409)
  if (action==='resume') return changed(await change(env,row,'enabled=1'))
  return changed(await change(env,row,'enabled=0,model=?,verified=?',model,now()))
}

export async function handleOwner(request,env,ctx) {
  if (!await isOwner(request,env)) return fail('forbidden',403)
  const {pathname} = new URL(request.url)
  const method = request.method
  if (method==='GET' && pathname==='/') return renderConsole(headers)
  if (method==='GET' && pathname==='/owner/callback') {
    let connected = false
    try {
      const cfg = await settings(env)
      if (cfg) {
        await finish(request,env,cfg)
        connected = true
      }
    } catch { /* Never reflect query parameters, provider errors or credentials. */ }
    return new Response(null,{status:303,headers:{...headers,'Set-Cookie':clearCookie,
      Location:connected?'/?signin=ok':'/?signin=failed'}})
  }
  try {
    if (method==='GET' && pathname==='/owner/status') {
      if (request.headers.has('Sec-Fetch-Site') && request.headers.get('Sec-Fetch-Site')!=='same-origin')
        return fail('forbidden',403)
      return await status(env,await read(env),await settings(env))
    }
    const action = /^\/owner\/(connect|verify|resume|pause|disconnect)$/.exec(pathname)?.[1]
    if (method!=='POST' || !action) return fail('not_found',404)
    const data = await input(request)
    if (!data || !Number.isSafeInteger(data.revision)) return fail('invalid_request',400)
    return await update(env,await read(env),await settings(env),action,data)
  } catch { return fail('unavailable',503) }
}
