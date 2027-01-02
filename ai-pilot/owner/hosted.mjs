import { completed, events, responseBody } from '../responses.mjs'
import { base64url, digest, fetchJSON, now, open, ownerSettings, random, requireTrue, seal, sealKey, validateJWT } from './auth.mjs'

const ISSUER = 'https://auth.openai.com'
const API = 'https://api.openai.com/v1'
const COOKIE = '__Host-iumrah-owner'
const TTL = 600
export const clearCookie = COOKIE+'=; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=0'

// This is a LOCAL opt-in for one reviewed partner contract, not an OpenAI scope.
// No public-client registration, fallback billing, refresh tokens or inferred grants.
export async function settings(env) {
  try {
    requireTrue(env.SIWC_APPROVED_PROFILE==='hosted-plan-responses-v1')
    const {SIWC_CLIENT_ID:id, SIWC_CLIENT_AUTH:method, SIWC_CLIENT_SECRET:secret} = env
    requireTrue(typeof id==='string' && /^[a-zA-Z0-9_-]+$/.test(id))
    requireTrue((method==='none' && !secret) ||
      (method==='client_secret_post' && typeof secret==='string' && secret.trim()))
    const plan = env.SIWC_PLAN_SCOPES.trim().split(/\s+/)
    requireTrue(plan.every(s=>/^[\x21\x23-\x5B\x5D-\x7E]+$/.test(s) &&
      !['openid','profile','email','address','phone','offline_access'].includes(s.toLowerCase())))
    const scope = ['openid','profile','email',...new Set(plan)].join(' ')
    const key = await sealKey(env)
    const redirect = env.OWNER_ORIGIN+'/owner/callback'
    const binding = await digest(JSON.stringify([ownerSettings(env),redirect,id,method,scope,env.SIWC_APPROVED_PROFILE,
      await digest(env.OWNER_SEAL_KEY)]))
    return {key,binding,id,method,secret,scope,plan,redirect}
  } catch { return null }
}

async function discovery(cfg) {
  const doc = await fetchJSON(ISSUER+'/.well-known/openid-configuration')
  requireTrue(doc.issuer===ISSUER)
  for (const field of ['authorization_endpoint','token_endpoint','jwks_uri']) {
    const url = new URL(doc[field])
    requireTrue(url.origin===ISSUER && !url.username && !url.password && !url.hash)
  }
  if (doc.token_endpoint_auth_methods_supported)
    requireTrue(doc.token_endpoint_auth_methods_supported.includes(cfg.method))
  return doc
}

export async function start(env, cfg, revision) {
  const metadata = await discovery(cfg)
  const state = random(), browser = random(), verifier = random(), nonce = random()
  const challenge = await digest(state)
  const sealed = await seal(cfg.key,'flow:'+cfg.binding+':'+challenge,{nonce,verifier,revision})
  await env.AI_DB.prepare('DELETE FROM owner_flow WHERE expires <= ?').bind(now()).run()
  await env.AI_DB.prepare('INSERT INTO owner_flow (challenge,browser,sealed,revision,expires) VALUES (?,?,?,?,?)')
    .bind(challenge,await digest(browser),sealed,revision,now()+TTL).run()
  const url = new URL(metadata.authorization_endpoint)
  url.search = new URLSearchParams({
    response_type:'code',client_id:cfg.id,redirect_uri:cfg.redirect,scope:cfg.scope,
    state,nonce,code_challenge_method:'S256',code_challenge:await digest(verifier)
  }).toString()
  return {url:url.href, cookie:COOKIE+'='+browser+'; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age='+TTL}
}

function clientFields(cfg) {
  const fields = {client_id:cfg.id}
  if (cfg.method==='client_secret_post') fields.client_secret = cfg.secret
  return fields
}

export async function finish(request, env, cfg) {
  const params = new URL(request.url).searchParams
  const state = params.get('state')
  const browser = request.headers.get('Cookie')?.split(/;\s*/).find(c=>c.startsWith(COOKIE+'='))?.slice(COOKIE.length+1)
  requireTrue(browser && /^[\w-]{43}$/.test(state) && params.getAll('state').length===1)
  const challenge = await digest(state)
  const row = await env.AI_DB.prepare('DELETE FROM owner_flow WHERE challenge=? AND browser=? RETURNING *')
    .bind(challenge,await digest(browser)).first()
  requireTrue(row && row.expires>now() && !params.has('error') && params.getAll('code').length===1 &&
    params.get('code') && (!params.has('iss') || params.get('iss')===ISSUER))
  const flow = await open(cfg.key,'flow:'+cfg.binding+':'+challenge,row.sealed)
  requireTrue(flow.revision===row.revision)
  const metadata = await discovery(cfg)
  const tokens = await fetchJSON(metadata.token_endpoint,{
    method:'POST', body:new URLSearchParams({...clientFields(cfg),grant_type:'authorization_code',
      code:params.get('code'),code_verifier:flow.verifier,redirect_uri:cfg.redirect})
  })
  const p = await validateJWT(tokens.id_token,ISSUER,cfg.id,metadata.jwks_uri)
  requireTrue(p.nonce===flow.nonce && p.iat>=now()-TTL-30 &&
    (p.azp===undefined || p.azp===cfg.id) &&
    (!Array.isArray(p.aud) || p.aud.length===1 || p.azp===cfg.id))
  const accessToken = tokens.access_token
  requireTrue(typeof accessToken==='string' && /^[\x21-\x7E]{1,24576}$/.test(accessToken) &&
    tokens.token_type?.toLowerCase()==='bearer' && Number.isSafeInteger(tokens.expires_in) &&
    tokens.expires_in>60 && typeof tokens.scope==='string' &&
    cfg.plan.every(scope=>tokens.scope.split(/\s+/).includes(scope)))
  if (p.at_hash) {
    const hash = await crypto.subtle.digest('SHA-256',new TextEncoder().encode(accessToken))
    requireTrue(p.at_hash===base64url(hash.slice(0,16)))
  }
  // A single pilot session can never exceed 4h even with a longer provider grant.
  const expires = now()+Math.min(tokens.expires_in,14400)
  const record = await seal(cfg.key,'grant:'+cfg.binding+':'+expires,{accessToken,expires})
  const changed = await env.AI_DB.prepare(`UPDATE owner_config SET sealed=?,binding=?,expires=?,
    model=NULL,verified=NULL,enabled=0,revision=revision+1 WHERE id=1 AND revision=? RETURNING revision`)
    .bind(record,cfg.binding,expires,flow.revision).first()
  requireTrue(changed)
}

export async function readGrant(row,cfg) {
  requireTrue(row.sealed && row.binding===cfg.binding)
  const grant = await open(cfg.key,'grant:'+cfg.binding+':'+row.expires,row.sealed)
  requireTrue(grant.expires===row.expires && grant.accessToken)
  return grant.accessToken
}

// Local revocation is always performed first by the caller.
export async function revoke(row,cfg) {
  try {
    const token = await readGrant(row,cfg)
    const metadata = await discovery(cfg)
    const endpoint = new URL(metadata.revocation_endpoint)
    requireTrue(endpoint.origin===ISSUER && !endpoint.username && !endpoint.password && !endpoint.hash)
    const result = await fetch(endpoint.href,{method:'POST',redirect:'error',signal:AbortSignal.timeout(6000),
      body:new URLSearchParams({...clientFields(cfg),token,token_type_hint:'access_token'})})
    return result.ok
  } catch { return false }
}

export async function catalogue(token) {
  const {models} = await fetchJSON(API+'/models',{headers:{Authorization:'Bearer '+token}})
  requireTrue(Array.isArray(models))
  const seen = new Set()
  const visible = []
  for (const m of models) {
    if (m?.visibility!=='list' || typeof m.slug!=='string' || !/^[\w.-]{1,128}$/.test(m.slug) || seen.has(m.slug)) continue
    seen.add(m.slug)
    visible.push({id:m.slug,label:typeof m.display_name==='string' && m.display_name.trim() ?
      m.display_name.slice(0,120) : m.slug})
  }
  return visible
}

export async function probe(token,model) {
  const r = await fetch(API+'/responses',{
    method:'POST',redirect:'error',signal:AbortSignal.timeout(30000),
    headers:{Authorization:'Bearer '+token,'Content-Type':'application/json',Accept:'text/event-stream'},
    body:JSON.stringify(responseBody(model,[{role:'user',content:'Reply with only OK.'}],'en',false,{v:1}))
  })
  if (!r.ok) {
    r.body?.cancel().catch(()=>{})
    throw Object.assign(new Error('upstream',{cause:r.status}),{retryAfter:r.headers.get('retry-after')})
  }
  requireTrue(r.body && r.headers.get('Content-Type')?.toLowerCase().startsWith('text/event-stream'))
  let output = ''
  for await (const item of events(r.body)) {
    requireTrue(!['error','response.failed','response.incomplete','response.refusal.delta'].includes(item.type))
    if (item.type==='response.created') requireTrue(item.response?.model===model)
    if (item.type==='response.output_text.delta' && typeof item.delta==='string') {
      output += item.delta
      requireTrue(output.length<=64)
    }
    if (item.type==='response.completed') {
      requireTrue(completed(item.response,model) && output.trim()==='OK' &&
        !item.response.output.some(entry=>entry.type==='function_call'))
      return
    }
  }
  throw new Error('incomplete')
}
