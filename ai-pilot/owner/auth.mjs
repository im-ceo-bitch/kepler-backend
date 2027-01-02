import {boundedBytes,discardResponse,fetchHeaders} from '../io.mjs'
// No secrets in errors, cookies or API responses. Only fixed issuers can supply keys.
const encoder = new TextEncoder()
const decoder = new TextDecoder('utf-8', {fatal:true})
const bytes = s => encoder.encode(s)
export const now = () => Math.floor(Date.now()/1000)
export const base64url = b => btoa(String.fromCharCode(...new Uint8Array(b)))
  .replaceAll('+','-').replaceAll('/','_').replace(/=+$/,'')
const decode = s => Uint8Array.from(atob(s.replaceAll('-','+').replaceAll('_','/')), c=>c.charCodeAt(0))
export const random = () => base64url(crypto.getRandomValues(new Uint8Array(32)))
export const digest = async value => base64url(await crypto.subtle.digest('SHA-256', bytes(value)))

export function requireTrue(value) {
  if (!value) throw new Error('validation_failed')
}

export async function fetchJSON(url, init={}) {
  const signal=AbortSignal.timeout(12000)
  const r=await fetchHeaders(signal,()=>fetch(url,{...init,redirect:'error',signal}))
  if(r.status!==200 || r.redirected || r.headers.get('content-type')?.split(';')[0].trim().toLowerCase()!=='application/json'){
    discardResponse(r)
    throw new Error('upstream',{cause:r.status})
  }
  return JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(await boundedBytes(r,signal,1048576)))
}

export async function validateJWT(token, issuer, audience, keysURL) {
  requireTrue(typeof token==='string' && token.length<=24576 && /^[\w-]+\.[\w-]+\.[\w-]+$/.test(token))
  const [header, body, signature] = token.split('.')
  const h = JSON.parse(decoder.decode(decode(header)))
  requireTrue(h.alg==='RS256' && !h.crit && typeof h.kid==='string' && h.kid)
  const {keys} = await fetchJSON(keysURL)
  const jwk = keys.filter(k=>k.kid===h.kid && k.kty==='RSA' && (!k.alg||k.alg===h.alg) && (!k.use||k.use==='sig'))
  requireTrue(jwk.length===1)
  const alg = {name:'RSASSA-PKCS1-v1_5', hash:'SHA-256'}
  const key = await crypto.subtle.importKey('jwk', jwk[0], alg, false, ['verify'])
  requireTrue(key.algorithm.modulusLength>=2048 &&
    await crypto.subtle.verify(alg.name, key, decode(signature), bytes(header+'.'+body)))
  const p = JSON.parse(decoder.decode(decode(body)))
  const time = now()
  requireTrue(p.iss===issuer && typeof p.sub==='string' && p.sub.length>0 &&
    (p.aud===audience || (Array.isArray(p.aud) && p.aud.includes(audience))) &&
    Number.isInteger(p.exp) && p.exp>time && Number.isInteger(p.iat) && p.iat<=time+30 && p.iat<p.exp &&
    (p.nbf===undefined || (Number.isInteger(p.nbf) && p.nbf<=time)))
  return p
}

export function ownerSettings(env) {
  if (direct(env)) {
    const email=env.SIWC_OWNER_EMAIL===undefined?env.OWNER_EMAIL:env.SIWC_OWNER_EMAIL
    requireTrue(/^https:\/\/[a-z0-9.-]+$/.test(env.OWNER_ORIGIN) && new URL(env.OWNER_ORIGIN).origin===env.OWNER_ORIGIN &&
      typeof email==='string' && /^[^\s@,;]+@[^\s@,;]+$/.test(email))
    return {issuer:'https://auth.openai.com',aud:env.SIWC_CLIENT_ID,email:email.toLowerCase()}
  }
  requireTrue(env.OWNER_AUTH===undefined || env.OWNER_AUTH==='access-v1')
  const domain = env.ACCESS_TEAM_DOMAIN
  requireTrue(/^https:\/\/[a-z0-9.-]+$/.test(env.OWNER_ORIGIN) &&
    new URL(env.OWNER_ORIGIN).origin===env.OWNER_ORIGIN &&
    /^[a-z0-9-]+\.cloudflareaccess\.com$/.test(domain) &&
    typeof env.ACCESS_AUD==='string' && env.ACCESS_AUD.trim() &&
    /^[^\s@,;]+@[^\s@,;]+$/.test(env.OWNER_EMAIL))
  return {issuer:'https://'+domain, aud:env.ACCESS_AUD, email:env.OWNER_EMAIL.toLowerCase()}
}

export async function isOwner(request, env) {
  try {
    if (new URL(request.url).origin!==env.OWNER_ORIGIN) return false
    if (direct(env)) return !!await session(request,env)
    const {issuer,aud,email} = ownerSettings(env)
    const claims = await validateJWT(request.headers.get('Cf-Access-Jwt-Assertion'),
      issuer, aud, issuer+'/cdn-cgi/access/certs')
    return claims.type==='app' && typeof claims.email==='string' && claims.email.toLowerCase()===email
  } catch { return false }
}

export async function sealKey(env) {
  const raw = decode(env.OWNER_SEAL_KEY)
  requireTrue(raw.length===32)
  return crypto.subtle.importKey('raw',raw,'AES-GCM',false,['encrypt','decrypt'])
}

export async function seal(key, binding, value) {
  const iv = crypto.getRandomValues(new Uint8Array(12))
  const encrypted = await crypto.subtle.encrypt({name:'AES-GCM',iv,additionalData:bytes(binding)},
    key,bytes(JSON.stringify(value)))
  return base64url(iv)+'.'+base64url(encrypted)
}

export async function open(key,binding,record) {
  const [iv,encrypted] = record.split('.')
  const plain = await crypto.subtle.decrypt({name:'AES-GCM',iv:decode(iv),additionalData:bytes(binding)},
    key,decode(encrypted))
  return JSON.parse(decoder.decode(plain))
}

// Isolated owner login. Neither the session nor the OpenAI tokens are exposed
// to page scripts. Switching client, owner, key or host invalidates the cookie.
const sessionName='__Host-iumrah-admin'
const sessionFlags='; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age='
export const endSession=sessionName+'='+sessionFlags+'0'
export const direct=env=>env.OWNER_AUTH==='chatgpt-v1'

async function sessionBinding(env) {
  const owner=ownerSettings(env)
  requireTrue(direct(env) && /^[a-zA-Z0-9_-]+$/.test(env.SIWC_CLIENT_ID||''))
  await sealKey(env)
  return digest(JSON.stringify([env.OWNER_ORIGIN,owner.email,env.SIWC_CLIENT_ID,await digest(env.OWNER_SEAL_KEY)]))
}
export async function sessionHash(request) {
  const cookies=(request.headers.get('Cookie')||'').split(/;\s*/).filter(x=>x.startsWith(sessionName+'='))
  const value=cookies[0]?.slice(sessionName.length+1)
  requireTrue(cookies.length===1 && /^[\w-]{43}$/.test(value))
  return digest(value)
}
export async function session(request,env) {
  const hash=await sessionHash(request)
  const binding=await sessionBinding(env)
  return env.AI_DB.prepare('SELECT subject FROM owner_session WHERE id=1 AND session_hash=? AND binding=? AND expires>unixepoch()')
    .bind(hash,binding).first()
}
export async function authorizeSession(env,subject) {
  const value=random(), binding=await sessionBinding(env)
  const next=await env.AI_DB.prepare(`INSERT INTO owner_session(id,subject,binding,session_hash,expires)
    VALUES(1,?,?,?,unixepoch()+3600) ON CONFLICT(id) DO UPDATE SET
    binding=excluded.binding,session_hash=excluded.session_hash,expires=excluded.expires
    WHERE owner_session.subject=excluded.subject RETURNING id`)
    .bind(subject,binding,await digest(value)).first()
  requireTrue(next?.id===1)
  return sessionName+'='+value+sessionFlags+'3600'
}
export async function logout(request,env) {
  const hash=await sessionHash(request)
  await env.AI_DB.prepare('DELETE FROM owner_flow WHERE EXISTS (SELECT 1 FROM owner_session WHERE id=1 AND session_hash=?)').bind(hash).run()
  await env.AI_DB.prepare('UPDATE owner_session SET expires=0,session_hash=NULL WHERE id=1 AND session_hash=?')
    .bind(hash).run()
}
