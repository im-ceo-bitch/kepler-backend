"""Closed browser rehearsal. All requests served by Playwright in memory."""
import json, os, subprocess, time
from pathlib import Path
from playwright.sync_api import sync_playwright
root=Path(__file__).resolve().parents[1]
code="""import {renderConsole} from './owner/page.mjs'
const r=renderConsole({},true)
console.log(JSON.stringify([await r.text(),r.headers.get('content-security-policy')]))"""
html,csp=json.loads(subprocess.check_output(['node','--input-type=module','-e',code],cwd=root))
origin='https://owner.invalid'
with sync_playwright() as pw:
 b=pw.chromium.launch(executable_path=os.environ.get('CHROMIUM','/usr/bin/chromium'))
 for w in [320,390,820,1280]:
  page=b.new_page(viewport={'width':w,'height':844},locale="ru-RU",reduced_motion='reduce')
  errors=[];events=[]
  state=dict(configured=True,enabled=True,stored=True,connected=True,verified=int(time.time()),expires=int(time.time())+1800,
    model='local-model',models=[{'label':'Локальная проверка','id':'local-model'}],revision=3,
    pilot=dict(ownerOnly=True,bound=True),usage={'used':1,'limit':160,'retryAt':None})
  def route(r):
   req=r.request
   url=req.url
   if url==origin+'/':
    r.fulfill(body=html,content_type='text/html; charset=utf-8',headers={'Content-Security-Policy':csp})
   elif url==origin+'/owner/status':r.fulfill(json=state)
   elif url==origin+'/owner/inventory':r.fulfill(json={'Makkah':'empty','Madinah':'unavailable'})
   elif url==origin+'/owner/question':
    data=req.post_data_json
    assert data['text']=='Проверка' and data['revision']==3 and req.method=='POST' and req.headers.get('origin')==origin
    events.append(data['runId'])
    r.fulfill(content_type='application/x-ndjson; charset=utf-8',body=''.join(json.dumps(event)+'\n' for event in [
      {'type':'delta','text':'Привет. '},{'type':'delta','text':'<b>Текст</b>'},{'type':'done'}]))
   elif url==origin+'/owner/pause':
    state.update(enabled=False,revision=4)
    r.fulfill(json={'ok':True,'revision':4})
   else:errors.append('Unexpected '+url);r.abort()
  page.route('**/*',route)
  page.on('pageerror',lambda m:errors.append(str(m)))
  page.set_default_timeout(4000)
  page.goto(origin+'/')
  page.wait_for_selector('#ask')
  assert page.locator('#pair').is_hidden() and page.locator('#unpair').is_hidden()
  assert page.locator('#ask').is_disabled() and not events
  page.click('#inventory')
  page.wait_for_function("()=>document.querySelector('#inventoryStatus').textContent.includes('пусто')")
  page.fill('#prompt','Проверка')
  page.click('#ask')
  page.wait_for_function("()=>document.querySelector('#questionStatus').textContent.includes('получен')")
  assert page.locator('#answer').inner_text()=='Привет. <b>Текст</b>'
  assert page.locator('#answer b').count()==0 and len(events)==1
  assert page.evaluate('()=>document.documentElement.scrollWidth<=innerWidth && document.images[0].naturalWidth>0')
  if os.environ.get('QA_SCREENS') and w in [390,1280]:
   page.screenshot(path=str(Path(os.environ['QA_SCREENS'])/f'owner{w}.png'),full_page=True)
  page.click('#pause')
  page.wait_for_selector('#resume')
  assert page.locator('#ask').is_hidden() and page.locator('#prompt').input_value()=='' and page.locator('#answer').text_content()==''
  assert not errors,errors
  page.close()
  print('PASS owner-only Chromium',w,'CSS px, no mobile UI, catalogue, explicit send, streamed plain text, pause and clear, no overflow. Local endpoints.')
 b.close()
