import { completed, events, responseBody, streamFailureStatus } from '../responses.mjs'
import { discardResponse, fetchHeaders } from '../io.mjs'
import { authorizeSession, direct, session, sessionHash, base64url, digest, fetchJSON, now, open, ownerSettings, random, requireTrue, seal, sealKey, validateJWT } from './auth.mjs'

const ISSUER = 'https://auth.openai.com'
const API = 'https://api.openai.com/v1'
const COOKIE = '__Host-iumrah-owner'
const TTL = 600
const MAX_SESSION = 14400
const validBearer = token => typeof token==='string' && token.length<=24576 &&
  /^[a-zA-Z0-9._~+/-]+=*$/.test(token) && !/^sk-/i.test(token)
const validModel = name => typeof name==='string' && /^[\w.-]{1,128}$/.test(name)
export const clearCookie = COOKIE+'=; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=0'

// This is a LOCAL opt-in for one reviewed partner contract, not an OpenAI scope.
// No public-client registration, fallback billing, refresh tokens or inferred grants.
export async function settings(env,identity=false) {
  try {
    if (identity) requireTrue(direct(env))
    else requireTrue(env.SIWC_APPROVED_PROFILE==='hosted-plan-responses-v1')
    const {SIWC_CLIENT_ID:id, SIWC_CLIENT_AUTH:method, SIWC_CLIENT_SECRET:secret} = env
    requireTrue(typeof id==='string' && /^[a-zA-Z0-9_-]+$/.test(id))
    requireTrue((method==='none' && !secret) ||
      (['client_secret_basic','client_secret_post'].includes(method) && typeof secret==='string' && secret.trim()))
    if (!identity) requireTrue(typeof env.SIWC_PLAN_SCOPES==='string' && env.SIWC_PLAN_SCOPES.length<=2048)
    const plan = identity ? [] : env.SIWC_PLAN_SCOPES.trim().split(/\s+/)
    requireTrue(plan.every(s=>/^[\x21\x23-\x5B\x5D-\x7E]+$/.test(s) &&
      !['openid','profile','email','address','phone','offline_access'].includes(s.toLowerCase())))
    const scope = ['openid','profile','email',...new Set(plan)].join(' ')
    const key = await sealKey(env)
    const redirect = env.OWNER_ORIGIN+'/owner/callback'
    const owner = ownerSettings(env)
    // A separate, operator-pinned ChatGPT address never changes who can
    // administer the pilot. An empty or malformed override is not a fallback.
    const selected = env.SIWC_OWNER_EMAIL===undefined ? owner.email : env.SIWC_OWNER_EMAIL
    requireTrue(typeof selected==='string' && selected.length<=254 &&
      /^[^\s@,;<>:\x00-\x1f\x7f]{1,64}@[^\s@,;<>:\x00-\x1f\x7f]+$/.test(selected))
    const [local,domain] = selected.split('@')
    requireTrue(!local.startsWith('.') && !local.endsWith('.') && !local.includes('..') &&
      domain.includes('.') && domain.split('.').every(label=>/^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/i.test(label)))
    const email = selected.toLowerCase()
    // Invalidate sessions created before the owner email check was mandatory.
    const binding = await digest(JSON.stringify(['verified-owner-v2',owner,email,redirect,id,method,scope,env.SIWC_APPROVED_PROFILE,
      await digest(env.OWNER_SEAL_KEY)]))
    return {key,binding,id,method,secret,scope,plan,redirect,email,identity}
  } catch { return null }
}

async function discovery(cfg) {
  const doc = await fetchJSON(ISSUER+'/.well-known/openid-configuration')
  requireTrue(doc.issuer===ISSUER)
  for (const field of ['authorization_endpoint','token_endpoint','jwks_uri']) {
    requireTrue(typeof doc[field]==='string')
    const url = new URL(doc[field])
    requireTrue(url.origin===ISSUER && !url.username && !url.password && !url.hash)
  }
  for (const [field,required] of [
    ['token_endpoint_auth_methods_supported',cfg.method],['response_types_supported','code'],
    ['code_challenge_methods_supported','S256'],['id_token_signing_alg_values_supported','RS256']
  ]) if (doc[field]!==undefined) requireTrue(Array.isArray(doc[field]) && doc[field].includes(required))
  requireTrue(doc.authorization_response_iss_parameter_supported===undefined ||
    typeof doc.authorization_response_iss_parameter_supported==='boolean')
  return doc
}

export async function start(env, cfg, revision,request) {
  const metadata = await discovery(cfg)
  const state = (cfg.identity?'i_':'')+random(), browser = random(), verifier = random(), nonce = random()
  const challenge = await digest(state)
  const expires = now()+TTL
  const sealed = await seal(cfg.key,'flow:'+cfg.binding+':'+challenge,{nonce,verifier,revision,expires,
    admin:direct(env) && !cfg.identity ? await sessionHash(request) : null,
    requireIssuer:metadata.authorization_response_iss_parameter_supported===true})
  await env.AI_DB.prepare('DELETE FROM owner_flow WHERE expires <= ?').bind(now()).run()
  const saved=await env.AI_DB.prepare(`INSERT INTO owner_flow(challenge,browser,sealed,revision,expires)
    SELECT ?,?,?,?,? WHERE (SELECT count(*) FROM owner_flow) < ? RETURNING challenge`)
    .bind(challenge,await digest(browser),sealed,revision,expires,cfg.identity?24:32).first()
  requireTrue(saved?.challenge===challenge)
  const url = new URL(metadata.authorization_endpoint)
  url.search = new URLSearchParams({
    response_type:'code',client_id:cfg.id,redirect_uri:cfg.redirect,scope:cfg.scope,
    state,nonce,code_challenge_method:'S256',code_challenge:await digest(verifier)
  }).toString()
  return {url:url.href, cookie:COOKIE+'='+browser+'; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age='+TTL}
}

function clientHeaders(cfg) {
  if (cfg.method!=='client_secret_basic') return {}
  const encode=value=>new URLSearchParams({x:value}).toString().slice(2)
  return {Authorization:'Basic '+btoa(encode(cfg.id)+':'+encode(cfg.secret))}
}

function clientFields(cfg) {
  if (cfg.method==='client_secret_basic') return {}
  const fields = {client_id:cfg.id}
  if (cfg.method==='client_secret_post') fields.client_secret = cfg.secret
  return fields
}

// validateJWT restricts the signature to RS256. Its OIDC hash claims use
// the left half of SHA-256, including when the upstream supplies c_hash.
async function checkHash(claim,value) {
  if (claim===undefined) return
  const hash = await crypto.subtle.digest('SHA-256',new TextEncoder().encode(value))
  requireTrue(claim===base64url(hash.slice(0,16)))
}

export async function finish(request, env, cfg) {
  const params = new URL(request.url).searchParams
  const state = params.get('state')
  const cookies = (request.headers.get('Cookie')||'').split(/;\s*/).filter(c=>c.startsWith(COOKIE+'='))
  const browser = cookies[0]?.slice(COOKIE.length+1)
  requireTrue(cookies.length===1 && /^[\w-]{43}$/.test(browser) &&
    (cfg.identity?/^i_[\w-]{43}$/:/^[\w-]{43}$/).test(state) && params.getAll('state').length===1)
  const challenge = await digest(state)
  const row = await env.AI_DB.prepare('DELETE FROM owner_flow WHERE challenge=? AND browser=? RETURNING *')
    .bind(challenge,await digest(browser)).first()
  const code = params.get('code')
  requireTrue(row && row.expires>now() && params.getAll('code').length===1 && /^[\x21-\x7E]{1,8192}$/.test(code) &&
    !['error','access_token','id_token','refresh_token'].some(key=>params.has(key)) &&
    (!params.has('iss') || (params.getAll('iss').length===1 && params.get('iss')===ISSUER)))
  const flow = await open(cfg.key,'flow:'+cfg.binding+':'+challenge,row.sealed)
  requireTrue(flow.revision===row.revision && flow.expires===row.expires && (!flow.requireIssuer || params.has('iss')))
  if (direct(env) && !cfg.identity) requireTrue(flow.admin===await sessionHash(request))
  const metadata = await discovery(cfg)
  const issued = now()
  requireTrue(flow.expires>issued)
  const tokens = await fetchJSON(metadata.token_endpoint,{
    method:'POST',headers:clientHeaders(cfg), body:new URLSearchParams({...clientFields(cfg),grant_type:'authorization_code',
      code,code_verifier:flow.verifier,redirect_uri:cfg.redirect})
  })
  const p = await validateJWT(tokens.id_token,ISSUER,cfg.id,metadata.jwks_uri)
  requireTrue(p.nonce===flow.nonce && p.iat>=now()-TTL-30 &&
    p.email_verified===true && typeof p.email==='string' && p.email.toLowerCase()===cfg.email &&
    (p.azp===undefined || p.azp===cfg.id) &&
    (!Array.isArray(p.aud) || p.aud.length===1 || p.azp===cfg.id))
  const subject=await digest(JSON.stringify([p.iss,cfg.id,p.sub]))
  if (cfg.identity) {
    // Identity-only login cannot grant model use, even if extra tokens arrive.
    await checkHash(p.c_hash,code)
    if (p.at_hash!==undefined) {
      requireTrue(typeof tokens.access_token==='string')
      await checkHash(p.at_hash,tokens.access_token)
    }
    requireTrue(flow.expires>now() && p.exp>now())
    return authorizeSession(env,subject)
  }
  if (direct(env)) requireTrue((await session(request,env))?.subject===subject)
  const accessToken = tokens.access_token
  requireTrue(validBearer(accessToken) && accessToken!==tokens.id_token && tokens.refresh_token===undefined &&
    tokens.token_type?.toLowerCase()==='bearer' && Number.isSafeInteger(tokens.expires_in) &&
    tokens.expires_in>60 && typeof tokens.scope==='string')
  const allowed = new Set(cfg.scope.split(' '))
  const granted = new Set(tokens.scope.split(/ +/))
  requireTrue(cfg.plan.every(scope=>granted.has(scope)) && [...granted].every(scope=>allowed.has(scope)))
  await checkHash(p.at_hash,accessToken)
  await checkHash(p.c_hash,code)
  // Count from the start of the exchange so neither token nor JWKS
  // latency extends the provider's lifetime or our 4-hour session ceiling.
  const expires = issued+Math.min(tokens.expires_in,MAX_SESSION)
  const record = await seal(cfg.key,'grant:'+cfg.binding+':'+expires,{accessToken,expires})
  requireTrue(flow.expires>now() && expires>now()+30 && p.exp>now())
  const changed = await env.AI_DB.prepare(`UPDATE owner_config SET sealed=?,binding=?,expires=?,
    model=NULL,verified=NULL,enabled=0,revision=revision+1 WHERE id=1 AND revision=? RETURNING revision`)
    .bind(record,cfg.binding,expires,flow.revision).first()
  requireTrue(changed)
}

async function decryptGrant(row,cfg) {
  requireTrue(row.sealed && row.binding===cfg.binding && Number.isSafeInteger(row.expires))
  const grant = await open(cfg.key,'grant:'+cfg.binding+':'+row.expires,row.sealed)
  requireTrue(grant.expires===row.expires && validBearer(grant.accessToken))
  return grant.accessToken
}

export async function readGrant(row,cfg) {
  const token = await decryptGrant(row,cfg)
  requireTrue(row.expires>now()+30 && row.expires<=now()+MAX_SESSION)
  return token
}

// Local revocation is always performed first by the caller.
export async function revoke(row,cfg) {
  try {
    // Provider tokens may outlive our shorter local session.
    const token = await decryptGrant(row,cfg)
    const metadata = await discovery(cfg)
    const endpoint = new URL(metadata.revocation_endpoint)
    requireTrue(endpoint.origin===ISSUER && !endpoint.username && !endpoint.password && !endpoint.hash)
    const signal=AbortSignal.timeout(6000)
    const result = await fetchHeaders(signal,()=>fetch(endpoint.href,{method:'POST',redirect:'error',signal,
      headers:clientHeaders(cfg),body:new URLSearchParams({...clientFields(cfg),token,token_type_hint:'access_token'})}))
    discardResponse(result)
    return !result.redirected && result.status===200
  } catch { return false }
}

export async function catalogue(token) {
  requireTrue(validBearer(token))
  const {models} = await fetchJSON(API+'/models',{headers:{Authorization:'Bearer '+token}})
  requireTrue(Array.isArray(models))
  const seen = new Set()
  const visible = []
  for (const m of models) {
    if (m?.visibility!=='list' || !validModel(m.slug) || seen.has(m.slug)) continue
    seen.add(m.slug)
    visible.push({id:m.slug,label:typeof m.display_name==='string' && m.display_name.trim() ?
      m.display_name.slice(0,120) : m.slug})
  }
  return visible
}

export async function probe(token,model) {
  requireTrue(validBearer(token) && validModel(model))
  const signal=AbortSignal.timeout(30000)
  const r = await fetchHeaders(signal,()=>fetch(API+'/responses',{
    method:'POST',redirect:'error',signal,
    headers:{Authorization:'Bearer '+token,'Content-Type':'application/json',Accept:'text/event-stream'},
    body:JSON.stringify(responseBody(model,[{role:'user',content:'Reply with only OK.'}],'en',false,{v:1,render:1,controls:1}))
  }))
  if (r.status!==200 || r.redirected) {
    discardResponse(r)
    throw Object.assign(new Error('upstream',{cause:r.status}),{retryAfter:r.headers.get('retry-after')})
  }
  if (!r.body || r.headers.get('Content-Type')?.split(';')[0].trim().toLowerCase()!=='text/event-stream') {
    discardResponse(r)
    throw new Error('invalid_provider_stream')
  }
  let output='',responseId,sequence=-1
  for await (const item of events(r.body,signal)) {
    signal.throwIfAborted()
    const failure=streamFailureStatus(item)
    if (failure) throw Object.assign(new Error('upstream',{cause:failure}),{retryAfter:r.headers.get('retry-after')})
    requireTrue(typeof item?.type==='string' &&
      !['error','response.failed','response.incomplete','response.cancelled','response.refusal.delta'].includes(item.type))
    if(item.sequence_number!==undefined) {
      requireTrue(Number.isSafeInteger(item.sequence_number) && item.sequence_number>sequence)
      sequence=item.sequence_number
    }
    if(item.type==='response.created') {
      requireTrue(!responseId && item.response?.model===model &&
        typeof item.response.id==='string' && item.response.id.length>0)
      responseId=item.response.id
    }
    if(item.type==='response.output_text.delta') {
      requireTrue(typeof item.delta==='string')
      output+=item.delta
      requireTrue(output.length<=64)
    }
    if(item.type==='response.completed') {
      // A provisional OK cannot justify enabling access. Require the terminal
      // response to contain exactly the text actually streamed by this model.
      requireTrue(completed(item.response,model) && output.trim()==='OK' &&
        (!responseId || item.response.id===responseId))
      const messages=item.response.output.filter(entry=>entry.type!=='reasoning')
      const final=messages[0]
      requireTrue(messages.length===1 && final.type==='message' && final.role==='assistant' &&
        final.status==='completed' && (final.phase==null || final.phase==='final_answer') &&
        Array.isArray(final.content) && final.content.every(part=>part?.type==='output_text' && typeof part.text==='string') &&
        final.content.map(part=>part.text).join('')===output)
      return
    }
  }
  throw new Error('incomplete')
}
