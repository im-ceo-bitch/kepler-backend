import {random} from './auth.mjs'
import {logo} from './brand.mjs'

export function renderLogin(headers,configured,failed) {
  const nonce=random()
  const csp="default-src 'none'; img-src data:; script-src 'nonce-"+nonce+"'; style-src 'nonce-"+nonce+
    "'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'; object-src 'none'"
  return new Response(`<!doctype html><html lang="ru"><head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">
<meta name="robots" content="noindex,nofollow,noarchive"><title>Вход · iumrah AI</title>
<style nonce="${nonce}">
*{box-sizing:border-box}
body{margin:0;color:#17171a;background:#fafafa;font:16px/1.48 -apple-system,BlinkMacSystemFont,"Segoe UI",Arial,sans-serif;display:flex;flex-direction:column;align-items:center;min-height:100vh;min-height:100svh}
header,footer{display:flex;align-items:center;gap:7px;color:#626266;font-size:14px}
header{padding:clamp(24px,6vh,62px) 0 28px;color:#101010;font-size:24px;font-weight:600;letter-spacing:-.06em}
header img{width:102px;height:auto}header span{padding-top:8px}
main{width:min(448px,92%);padding:clamp(22px,5vw,38px);margin:auto;background:white;border-radius:32px;border:1px solid #e6e6e9;box-shadow:0 6px 28px #10121805;text-align:center}
h1{letter-spacing:-.045em;font-weight:620;font-size:clamp(26px,5vw,32px);line-height:1.13;margin:16px auto 12px}
p{color:#636367;max-width:34ch;margin:0 auto 22px;letter-spacing:-.012em;text-wrap:pretty}
button{min-height:52px;background:#111;color:white;width:100%;font:inherit;font-weight:550;border:none;border-radius:40px;cursor:pointer;padding:12px 16px}
button:disabled{opacity:.55;cursor:wait}
button:focus-visible{outline:3px solid #107661;outline-offset:4px}
@media(prefers-reduced-motion:no-preference){button{transition:transform .15s,background .15s}button:active{transform:scale(.98)}}
small{display:block;color:#69696c;font-size:14px;margin-top:16px}
footer{padding:32px 0 max(32px,env(safe-area-inset-bottom))}
#notice{color:#9a3221;font-size:15px;margin:12px 0 16px}
#notice:empty{display:none}svg{display:block;margin:auto}
</style></head>
<body><header><img src="${logo}" alt="iumrah"><span>AI</span></header>
<main>
<svg viewBox="0 0 52 52" width="52" height="52" aria-hidden="true" stroke="#17171a" fill="none" stroke-width="2.4" stroke-linecap="round">
<path d="M16 22v-6a10 10 0 1 1 20 0v6"/><rect x="10" y="22" width="32" height="24" rx="7"/><path d="M26 33v3"/><circle cx="26" cy="32" r="1.25" fill="#17171a"/></svg>
<h1>Вход владельца</h1>
<p>${configured?'Войдите в аккаунт ChatGPT, чтобы управлять моделью и доступом к пилоту.':'Вход через ChatGPT станет доступен после настройки клиента OpenAI в Cloudflare.'}</p>
<div id="notice" role="alert">${failed?'Не удалось подтвердить вход. Проверьте аккаунт и повторите попытку.':''}</div>
${configured?'<button id="signin" data-oai-siwc-button lang="en">Continue with ChatGPT</button><small>Использование тарифа потребует отдельного согласия.</small>':'<button id="refresh">Проверить настройки</button>'}
<noscript>Для входа включите JavaScript.</noscript>
</main><footer>iumrah AI · Закрытая бета</footer>
<script nonce="${nonce}">
if (location.search) history.replaceState(null,'','/')
const signin=document.getElementById('signin')
if (signin) signin.onclick=async()=>{
  signin.disabled=true
  const notice=document.getElementById('notice')
  notice.textContent=''
  try {
    const r=await fetch('/owner/signin',{method:'POST',redirect:'error',cache:'no-store',credentials:'same-origin',
      headers:{'Content-Type':'application/json'},body:JSON.stringify({intent:'signin'}),signal:AbortSignal.timeout(17000)})
    if (!r.ok) throw Error()
    const url=new URL((await r.json()).url)
    if (url.origin!=='https://auth.openai.com') throw Error()
    location.assign(url.href)
  } catch {
    notice.textContent='Не удалось открыть вход OpenAI. Повторите попытку.'
    signin.disabled=false
  }
}
else document.getElementById('refresh').onclick=()=>location.replace('/')
addEventListener('pageshow',e=>{if(e.persisted) location.replace('/')})
</script></body></html>`,{headers:{...headers,'Content-Type':'text/html; charset=utf-8','Content-Security-Policy':csp}})
}
