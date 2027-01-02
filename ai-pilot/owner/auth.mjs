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
  const r = await fetch(url, {...init, redirect:'error', signal:AbortSignal.timeout(12000)})
  if (!r.ok) throw new Error('upstream', {cause:r.status})
  requireTrue(r.headers.get('Content-Type')?.toLowerCase().startsWith('application/json'))
  return r.json()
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
