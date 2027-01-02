import { random } from './auth.mjs'

// Isolated first-party console. Provider text and pairing codes are always inserted via textContent.
export function renderConsole(headers) {
  const nonce = random()
  const csp = "default-src 'none'; script-src 'nonce-"+nonce+"'; style-src 'nonce-"+nonce+
    "'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'; object-src 'none'"
  return new Response(`<!doctype html>
<html lang="ru"><head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Пилот · iumrah AI</title>
<style nonce="${nonce}">
*{box-sizing:border-box}
:root{font:16px/1.48 -apple-system,BlinkMacSystemFont,"Segoe UI",Arial,sans-serif;color:#152528;background:#f4f6f5;--muted:#556465;--ink:#142b2c;--green:#006555;--line:#dfe6e3}
body,h1,h2,h3,p{margin:0}
[hidden]{display:none!important}
body{min-height:100vh}
header{border-bottom:1px solid var(--line)}
.wrap{width:min(1080px,91%);margin:auto}
.bar,.row,.actions,.brand{display:flex;align-items:center;gap:12px}
.row,.bar{justify-content:space-between}
.bar{min-height:78px}
.brand{font-weight:650;letter-spacing:-.045em;font-size:22px;gap:9px}
.access{display:flex;align-items:center;gap:7px;color:var(--muted);font-size:14px}
svg{display:block;flex:none}
.intro{display:flex;align-items:center;justify-content:space-between;gap:16px;margin:62px 0 30px}
h1{font-size:clamp(30px,4.4vw,48px);line-height:1.06;letter-spacing:-.054em;font-weight:620}
h2{font-size:23px;letter-spacing:-.04em;font-weight:610;line-height:1.2}
h3{font-size:17px;letter-spacing:-.024em;font-weight:610}
.grid{display:grid;grid-template-columns:1.32fr 1fr;gap:22px;align-items:start}
section,dialog{background:white;border:1px solid var(--line);border-radius:24px;padding:clamp(22px,3.5vw,34px);box-shadow:0 5px 20px #17272204}
p{font-size:15px;color:var(--muted);margin-top:8px}
.badge{font-size:13px;font-weight:550;white-space:nowrap;display:inline-flex;align-items:center;gap:7px;color:#52605e}
.badge:before{content:"";width:7px;height:7px;border-radius:50%;background:#929f9d}
.badge[data-on=true]{color:var(--green)}
.badge[data-on=true]:before{background:#00876f;box-shadow:0 0 0 4px #ddf4ea}
button,select,a{font:inherit}
button,select{min-height:46px;border:1px solid transparent;background:var(--ink);color:white;padding:11px 19px;border-radius:13px;cursor:pointer;font-weight:550;font-size:15px;line-height:1.3;transition:background .16s,transform .16s}
button:hover:enabled{background:#264143}
button:active:enabled{transform:scale(.975)}
button:disabled{opacity:.5;cursor:default}
button.sub,select{border-color:#d6dfdb;color:var(--ink);background:white}
button.sub:hover:enabled,button.link:hover:enabled{background:#edf4f1}
button.link{border:none;background:transparent;color:var(--green);margin-left:-10px;padding:8px 10px}
button.danger{color:#a2382a}
button.red{background:#a2382a}
button.link.danger:hover:enabled{background:#fff1ef}
#refresh{padding:10px 12px;min-width:46px;display:flex;align-items:center;justify-content:center;gap:8px}
#connect{background:#191b1b}
button:focus-visible,select:focus-visible,a:focus-visible,summary:focus-visible{outline:3px solid #009a7c;outline-offset:3px}
.actions{margin-top:23px;gap:10px;flex-wrap:wrap}
label,summary{font-size:14px;font-weight:550}
select{width:100%;margin:8px 0 0}
.sep{border-top:1px solid var(--line);margin-top:25px;padding-top:24px}
details{margin-top:18px}
summary{cursor:pointer;color:var(--green)}
#receiptPanel{border-top:1px solid var(--line);margin-top:22px;padding-top:10px}
#receiptPanel summary{padding:12px 0;min-height:44px}
#receiptPanel p{margin:0 0 8px}
#receiptFacts{display:grid;grid-template-columns:minmax(0,auto) minmax(0,1fr);gap:7px 10px;font-size:14px;font-variant-numeric:tabular-nums;margin:10px 0 12px}
#receiptFacts dt{color:var(--muted)}
#receiptFacts dd{margin:0;text-align:right;overflow-wrap:anywhere;font-weight:550}
@media(max-width:390px){#receiptFacts{grid-template-columns:1fr;gap:1px}#receiptFacts dd{text-align:left;margin-bottom:8px}}
a{color:var(--green);text-underline-offset:3px}
.small,details p{font-size:14px;overflow-wrap:anywhere}
.note{margin-top:20px;background:#f1f6f4;border-radius:16px;padding:18px 20px}
.note p{color:#435c58}
#message{background:#e4f2eb;color:#114c40;margin:0 0 20px;padding:13px 17px;border-radius:13px}
#message[data-error=true]{color:#7b3128;background:#ffebe6}
#code{display:block;font:600 clamp(16px,5vw,22px)/1.25 ui-monospace,monospace;letter-spacing:.03em;overflow-wrap:anywhere;margin-bottom:4px}
#expiry{font-variant-numeric:tabular-nums;font-size:14px;color:#365c53}
.icon{color:#17695e}
footer{font-size:13px;color:var(--muted);margin:28px auto 52px;line-height:1.55}
dialog{width:min(440px,92%);color:var(--ink)}
dialog::backdrop{background:#11211f55}
@media(max-width:800px){.grid{grid-template-columns:1fr}.wrap{max-width:575px}.intro{margin:36px 0 20px}.bar{min-height:68px}}
@media(max-width:490px){#refresh span{display:none}.access{font-size:12px}.brand{font-size:20px}.row{flex-wrap:wrap;gap:9px}.actions button:not(.link){flex-grow:1}.grid{gap:16px}.note{padding:16px}section{border-radius:20px}}
@media(prefers-reduced-motion:reduce){button{transition:none}button:active:enabled{transform:none}}
</style></head>
<body>
<header><div class="wrap bar">
<div class="brand"><svg aria-hidden="true" width="34" height="34" viewBox="0 0 34 34" fill="none"><rect width="34" height="34" rx="11" fill="#0a5349"/><g stroke="#e9fff9" stroke-width="1.6" transform="rotate(33 17 17)"><ellipse cx="17" cy="17" rx="5.3" ry="11"/><ellipse cx="17" cy="17" rx="11" ry="5.3"/></g><circle cx="17" cy="17" r="2" fill="#bbfce0"/></svg>iumrah AI</div>
<div class="access"><svg width="16" height="16" aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7"><path d="M12 2l8 3v6q0 7-8 11-8-4-8-11V5z"/><path d="M8.5 11.5l2.4 2.4 4.8-5"/></svg>Только владелец</div>
</div></header>
<main class="wrap">
<div class="intro"><h1>Управление пилотом</h1>
<button id="refresh" class="sub" aria-label="Обновить состояние"><svg width="19" height="19" aria-hidden="true" viewBox="0 0 24 24" stroke="currentColor" stroke-width="1.7" fill="none" stroke-linecap="round" stroke-linejoin="round"><path d="M20 10A8 8 0 1 0 19 17M20 4v6h-6"/></svg><span>Обновить</span></button></div>
<p id="message" role="status" hidden></p>
<noscript>Включите JavaScript, чтобы управлять пилотом.</noscript>
<div class="grid">
<section aria-labelledby="model-title">
<div class="row"><h2 id="model-title">Модель ChatGPT</h2><span id="badge" class="badge" role="status">Проверяем</span></div>
<p id="intro">Получаем состояние подключения…</p>
<p id="budget" class="small" role="status" hidden></p>
<div id="locked" class="note" hidden>
<h3>Нужен доступ к тарифу</h3>
<p>Для работы через сервер Kepler требуется одобрение OpenAI на использование тарифа ChatGPT в веб‑приложении. Обычный вход подтверждает только личность.</p>
<details><summary>Как подключить</summary>
<p>Уточните у OpenAI условия для пилота с доступом с iPhone. После согласования настройте клиент, адрес возврата и выданные разрешения на сервере.</p>
<p><a href="https://developers.openai.com/siwc/website" target="_blank" rel="noopener noreferrer">Условия для веб‑приложений ↗</a></p>
</details></div>
<div id="signin" class="actions" hidden><button id="connect" data-oai-siwc-button lang="en">Sign in with ChatGPT</button></div>
<div id="selection" class="sep" hidden>
<label for="model">Доступные модели</label><select id="model"></select>
<p id="testInfo" class="small"></p>
<div class="actions">
<button id="verify">Проверить ответ</button>
<button id="resume">Включить в приложении</button>
<button id="pause" class="sub">Приостановить</button>
</div>
</div>
<details id="receiptPanel" hidden>
<summary>Последний ответ с карточками отелей</summary>
<p id="receiptStatus" role="status"></p>
<dl id="receiptFacts" hidden>
<dt>Модель</dt><dd id="receiptModel"></dd>
<dt>Версия настроек</dt><dd id="receiptRevision"></dd>
<dt>Карточек</dt><dd id="receiptCards"></dd>
<dt>До первого текста</dt><dd id="receiptFirst"></dd>
<dt>До завершения</dt><dd id="receiptElapsed"></dd>
<dt>Время ответа</dt><dd id="receiptWhen"></dd>
<dt>Конец ID запроса</dt><dd id="receiptRun"></dd>
</dl>
<p>Kepler измеряет время на сервере. Текст диалога и содержимое карточек здесь не сохраняются.</p>
<button id="receiptRefresh" class="link">Проверить ещё раз</button>
</details>
<div id="disconnectBox" class="sep" hidden><button class="link danger" id="disconnect">Отключить ChatGPT</button></div>
</section>
<section aria-labelledby="device-title">
<div class="row"><h2 id="device-title">Пилотный iPhone</h2>
<svg aria-hidden="true" class="icon" viewBox="0 0 24 24" width="26" height="26" fill="none" stroke="currentColor" stroke-width="1.55" stroke-linecap="round"><rect x="5.5" y="1.8" width="13" height="20.4" rx="3"/><path d="M10 5h4m-3.5 14h3"/></svg></div>
<p>Введите одноразовый код в разделе «Поддержка → iumrah AI». Он действует 10 минут и открывает доступ на 4 часа.</p>
<div id="pairBox" class="note" hidden><output id="code" aria-label="Код подключения"></output>
<div class="row"><span id="expiry"></span><button class="link" id="copy">Скопировать</button></div>
<p class="small">Код подходит только для одного входа. Новый код заменит текущий.</p></div>
<div class="actions"><button id="pair" class="sub">Получить код</button></div>
<div class="sep" id="dress" hidden>
<h3>Перед показом</h3>
<p id="channels" class="small"></p>
<p id="accessMode" class="small"></p>
<details><summary>Запросы за 15 минут</summary>
<p id="recent" role="status"></p>
<p class="small">До 50 последних запросов из журнала пилота, включая ручной поиск. Перед встречей проверьте выбранный режим на iPhone.</p>
</details>
</div>
<div class="sep"><h3>Доступ к приложению</h3>
<p>Поиск отелей работает отдельно от ChatGPT. Чтобы завершить все сеансы на устройствах, отключите их здесь.</p>
<button class="link danger" id="unpair">Отключить все устройства</button></div>
</section>
</div>
<footer id="version"></footer>
</main>
<dialog id="confirm" aria-labelledby="question"><h2 id="question"></h2><p id="detail"></p>
<div class="actions"><button id="cancel" class="sub" autofocus>Отмена</button><button id="accept" class="red">Отключить</button></div></dialog>
<script nonce="${nonce}">${clientScript}</script>
</body></html>`,{headers:{...headers,'Content-Type':'text/html; charset=utf-8','Content-Security-Policy':csp}})
}

// Keep browser code literal. Serializing a bundled function would capture
// esbuild helpers defined in the Worker that do not exist in the browser.
const clientScript = String.raw`(function client() {
  const $ = id=>document.getElementById(id)
  const show = (id,ok)=>$(id).hidden=!ok
  const fmt = seconds=>new Date(seconds*1000).toLocaleString('ru-RU',{dateStyle:'short',timeStyle:'short'})
  let state=null, busy=false, timer, deadline=0, reload
  const errors = {
    forbidden:'Доступ закрыт. Войдите через Cloudflare Access и обновите страницу.',
    stale:'В другой вкладке уже изменили настройки. Проверьте актуальное состояние.',
    not_configured:'Сервер ещё не настроен для подключения тарифа.',
    reauthorize:'Сеанс истёк или разрешение отозвано. Подключите ChatGPT заново.',
    provider_error:'Не получили подтверждённый ответ модели. Проверьте соединение и повторите проверку.',
    invalid_model:'Модель недоступна. Выберите другую из обновлённого списка.',
    limit:'Вызовы модели временно ограничены. Проверьте лимит пилота и доступность тарифа.'
  }
  function message(text,error=false) {
    $('message').textContent=text
    $('message').dataset.error=String(error)
    show('message',!!text)
  }
  async function api(action,data) {
    const options = {method:data?'POST':'GET',redirect:'error',credentials:'same-origin',cache:'no-store',
      signal:AbortSignal.timeout(55000)}
    if (data) {
      options.headers={'Content-Type':'application/json'}
      options.body=JSON.stringify(data)
    }
    const response=await fetch('/owner/'+action,options)
    const body=await response.json()
    if (!response.ok) throw new Error(body.error)
    return body
  }
  const blocked=u=>u===null || !!u?.retryAt || (u && u.used>=u.limit)
  function budget(data) {
    const u=data.usage
    show('budget',u!==undefined)
    $('budget').textContent=u===undefined?'':!u?
      'Не удалось проверить лимит пилота. Генерация приостановлена до восстановления счётчика.':
      u.limit===0?'Вызовы модели отключены в настройках пилота.':
      'За сутки зарезервировано '+u.used+' из '+u.limit+' вызовов модели на все устройства. '+
      (u.used>=u.limit?'Лимит исчерпан. ':'')+
      'Сброс в 00:00 UTC.'+(u.retryAt?' После ограничения провайдера пауза до '+fmt(u.retryAt)+'.':'')
  }
  function controls() {
    for (const element of document.querySelectorAll('button,select')) element.disabled=busy
    if (!state) return
    const chosen=$('model').value
    const tested=state.verified && chosen===state.model
    $('model').disabled=busy || state.enabled || !state.models.length
    $('resume').disabled=$('verify').disabled=busy || !!blocked(state.usage)
    show('pause',state.enabled)
    show('resume',!state.enabled && tested)
    show('verify',!state.enabled && !tested && !!chosen)
    $('testInfo').textContent=blocked(state.usage)?'После восстановления доступа обновите состояние.':state.catalogueUnavailable?'Каталог недоступен. Обновите страницу.':
      !state.models.length?'Для этого подключения пока нет доступных моделей.':
      state.enabled?'Чтобы сменить модель, сначала приостановите ответы в приложении.':
      tested?'Ответ проверен '+fmt(state.verified)+'. Модель готова к включению.':
      'Короткий тестовый запрос использует лимит вашего тарифа. Включить модель можно после проверки.'
  }
  let receiptEpoch=0
  function clearReceipt(close=true) {
    receiptEpoch++
    if (close) $('receiptPanel').open=false
    show('receiptFacts',false)
    for (const name of ['Status','Model','Revision','Cards','First','Elapsed','When','Run']) $('receipt'+name).textContent=''
  }
  async function readReceipt() {
    if (!$('receiptPanel').open || !state?.enabled || busy) return
    clearReceipt(false)
    const epoch=receiptEpoch
    $('receiptStatus').textContent='Запрашиваем результат у Kepler…'
    try {
      const {receipt:r}=await api('receipt')
      if (epoch!==receiptEpoch) return
      if (!r) {
        $('receiptStatus').textContent='Нет подтверждённого ответа с карточками для этой версии модели и активных устройств.'
        return
      }
      if (r.revision!==state.revision || r.model!==state.model) {
        $('receiptStatus').textContent='Настройки изменились. Обновите состояние консоли.'
        return
      }
      $('receiptModel').textContent=r.model
      $('receiptRevision').textContent=String(r.revision)
      $('receiptCards').textContent=String(r.cards)
      $('receiptFirst').textContent=r.firstTextMs+' мс'
      $('receiptElapsed').textContent=r.elapsedMs+' мс'
      $('receiptWhen').textContent=new Date(r.completedAt*1000).toLocaleString('ru-RU',{dateStyle:'short',timeStyle:'medium'})
      $('receiptRun').textContent='…'+r.runSuffix
      $('receiptStatus').textContent='Ответ сформирован на сервере.'
      show('receiptFacts',true)
    } catch {
      if (epoch===receiptEpoch) $('receiptStatus').textContent='Не удалось проверить ответ. Повторите запрос.'
    }
  }
  function render(data) {
    clearReceipt()
    show('receiptPanel',data.enabled)
    state=data
    budget(data)
    const pilot=data.pilot
    show('dress',!!pilot)
    const ready=data.enabled && !!data.usage && !blocked(data.usage) && !data.catalogueUnavailable
    $('channels').textContent=!pilot?'':!pilot.bound?'Приватный Kepler не подключён.':
      pilot.booking?'Kepler подключён. Тестовая запись включена в настройках.':'Kepler подключён. Запись брони выключена.'
    $('accessMode').textContent=!pilot?'':(ready?'Ответы модели включены. ':'Доступ к ответам модели не подтверждён. ')+
      (!pilot.deviceSpeech?'Голос выключен.':ready?'Голос включён в настройках. Нужна проверка разрешений iPhone.':'Голос требует доступной модели.')
    const r=pilot?.recent
    $('recent').textContent=!r?'Журнал недоступен.':!r.total?'Пока нет запросов.':
      'Всего '+r.total+' · завершено '+r.completed+' · в работе '+r.pending+' · отменено '+r.cancelled+' · ошибок '+r.failed
    if (data.modelRemoved) message('Выбранная модель исчезла из каталога. Генерация приостановлена.',true)
    clearTimeout(reload)
    if (data.connected) reload=setTimeout(refresh,Math.max(1000,data.expires*1000-Date.now()-29000))
    const limited=data.enabled && blocked(data.usage)
    $('badge').textContent=limited?'Ограничена':data.enabled?'Включена':data.connected?(data.verified?'На паузе':'Нужна проверка'):'Отключена'
    $('badge').dataset.on=String(data.enabled && !limited)
    $('intro').textContent=data.connected?
      (limited?'Ответы временно недоступны. ':data.enabled?'Ответы в приложении включены. ':'Генерация в приложении выключена. ')+'Сеанс до '+fmt(data.expires)+'.':
      data.stored?'Сеанс завершён или изменились настройки. Удалите прежнее подключение.':
      data.configured?'Войдите в ChatGPT, чтобы получить список моделей вашего тарифа.':
      'Подключение через Kepler пока недоступно.'
    show('locked',!data.configured)
    show('signin',data.configured && !data.stored)
    show('selection',data.connected)
    show('disconnectBox',data.stored)
    const select=$('model')
    select.replaceChildren()
    for (const m of data.models) select.add(new Option(m.label,m.id))
    if (data.enabled && !data.models.some(m=>m.id===data.model)) select.add(new Option(data.model,data.model))
    if (data.model && (data.enabled || data.models.some(m=>m.id===data.model))) select.value=data.model
    $('version').textContent='Kepler · Настройки модели, версия '+data.revision
    controls()
  }
  async function task(run,backup=false) {
    if (busy) return
    busy=true
    controls()
    message('')
    try { await run() }
    catch (error) {
      message(errors[error.message]||'Не удалось подтвердить операцию. Обновите состояние и проверьте подключение.',true)
      if (backup || error.message==='reauthorize') {
        try { render(await api('status')) } catch { /* preserve the original message */ }
      }
      if (!state) {
        $('intro').textContent='Не удалось загрузить состояние. Попробуйте обновить страницу.'
        $('badge').textContent='Нет данных'
      }
    } finally { busy=false; controls() }
  }
  const refresh=()=>task(async()=>render(await api('status')))
  function update(action) {
    return task(async()=>{
      clearReceipt()
      const data={revision:state.revision}
      if (action==='verify') {
        data.model=$('model').value
        message('Проверяем ответ модели…')
      }
      const result=await api(action,data)
      if (action==='connect') { location.assign(result.url); return }
      render(await api('status'))
      if (state.modelRemoved) return
      if (action==='disconnect') message(result.revoked?'Подключение удалено. Запрос на отзыв принят.':
        'Доступ через Kepler отключён. Отзыв у провайдера не подтверждён. Проверьте разрешения в ChatGPT.')
      if (action==='verify') message('Модель ответила на тест. Теперь её можно включить в приложении.')
    },true)
  }
  function clearCode() {
    clearInterval(timer)
    $('code').textContent=''
    show('pairBox',false)
    $('pair').textContent='Получить код'
  }
  function tick() {
    const seconds=Math.max(0,Math.ceil((deadline-Date.now())/1000))
    if (!seconds) { clearCode(); return }
    $('expiry').textContent='Осталось '+Math.floor(seconds/60)+':'+String(seconds%60).padStart(2,'0')
  }
  async function pair() {
    const start=Date.now()
    clearCode()
    const result=await api('pair',{})
    if (!result.code || !(result.expiresIn>0)) throw new Error()
    deadline=start+result.expiresIn*1000
    $('code').textContent=result.code
    show('pairBox',true)
    $('pair').textContent='Выдать новый код'
    timer=setInterval(tick,1000)
    tick()
  }
  function confirm(action) {
    const devices=action==='unpair'
    $('question').textContent=devices?'Отключить все устройства?':'Отключить ChatGPT?'
    $('detail').textContent=devices?'Сеансы пилота завершатся. Для повторного входа понадобится новый код.':
      'Kepler удалит подключение и остановит ответы модели. Доступ iPhone к поиску отелей сохранится.'
    $('accept').onclick=()=>{
      $('confirm').close()
      if (devices) task(async()=>{clearReceipt();await api('unpair',{});clearCode();message('Все устройства отключены.')})
      else update('disconnect')
    }
    $('confirm').showModal()
  }
  $('cancel').onclick=()=>$('confirm').close()
  $('refresh').onclick=refresh
  $('receiptPanel').ontoggle=()=>$('receiptPanel').open?readReceipt():clearReceipt(false)
  $('receiptRefresh').onclick=readReceipt
  $('model').onchange=controls
  for (const id of ['connect','verify','pause','resume']) $(id).onclick=()=>update(id)
  for (const id of ['disconnect','unpair']) $(id).onclick=()=>confirm(id)
  $('pair').onclick=()=>task(pair)
  $('copy').onclick=async()=>{
    tick()
    if (!$('code').textContent) return
    try {
      await navigator.clipboard.writeText($('code').textContent)
      $('copy').textContent='Скопировано'
      setTimeout(()=>$('copy').textContent='Скопировать',1800)
    } catch { message('Выделите код и скопируйте его вручную.',true) }
  }
  addEventListener('pagehide',()=>{clearCode();clearReceipt()})
  addEventListener('pageshow',e=>{if(e.persisted) refresh()})
  const signin=new URLSearchParams(location.search).get('signin')
  if (signin) history.replaceState(null,'','/')
  refresh().then(()=>{
    if (signin==='failed') message('Вход не завершён. Проверьте разрешения и начните заново.',true)
  })
})()`
