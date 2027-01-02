"""Render the actual bundled console in isolated Chromium. Only synthetic responses.
Requires Python playwright, Chromium and Node. No account, permission or network access."""
import json, os, re, subprocess, sys, tempfile
from pathlib import Path
from playwright.sync_api import sync_playwright

bundle=Path(sys.argv[1]).resolve()
worker=(bundle/'index.js').read_text()
# Resolve both local Wasm modules for Node without changing browser code.
imports=re.findall(r'^import ([\w$]+) from "\./([A-Za-z0-9._-]+\.wasm)";',worker,re.M)
assert len(imports)==2
with tempfile.TemporaryDirectory() as tmp:
    p=Path(tmp,'worker.mjs')
    args=['node',str(p)]
    for index,(name,filename) in enumerate(imports,start=2):
        args.append(str(bundle/filename))
        worker=worker.replace(f'import {name} from "./{filename}";',
          f'const {name} = new WebAssembly.Module(readFileSync(process.argv[{index}]));')
    p.write_text('import {readFileSync} from "node:fs";\n'+worker+
       '\nconst response=renderConsole({}); console.log(JSON.stringify([await response.text(),response.headers.get("content-security-policy")]));')
    html,csp=json.loads(subprocess.check_output(args))
assert 'nonce-' in csp
with sync_playwright() as pw:
    browser=pw.chromium.launch(executable_path=os.environ.get("CHROMIUM","/usr/bin/chromium"),headless=True)
    for width in (320,375,390,490,820,1280):
        page=browser.new_page(viewport={'width':width,'height':900},locale='ru-RU',reduced_motion='reduce')
        errors=[]; calls=[]
        page.on('pageerror',lambda e:errors.append(str(e)))
        origin='https://console.example.test'
        state=dict(configured=False,connected=False,stored=False,enabled=False,models=[],revision=0)
        state['pilot']=dict(bound=True,booking=False,deviceSpeech=False,recent=dict(total=4,completed=3,pending=0,cancelled=0,failed=1))
        def route(r):
            url=r.request.url
            calls.append(url)
            if url==origin+'/':
                r.fulfill(status=200,content_type='text/html; charset=utf-8',body=html,headers={'Content-Security-Policy':csp})
            elif url==origin+'/owner/status':
                r.fulfill(json=state)
            elif url==origin+'/owner/receipt':
                r.fulfill(json={'receipt':dict(model='fixture',revision=2,cards=2,firstTextMs=460,elapsedMs=1525,runSuffix='1043a7c9',completedAt=1786725000)})
            elif url==origin+'/owner/pair':
                r.fulfill(json={'code':'TEST-ONLY-DEMO','expiresIn':600})
            else:
                errors.append('unexpected outgoing request')
                r.abort()
        page.route('**/*',route)
        page.set_default_timeout(4000)
        page.goto(origin+'/')
        def check_width():
            assert page.evaluate('document.documentElement.scrollWidth<=innerWidth'),width
        page.wait_for_selector('#locked')
        page.click('#pair')
        page.wait_for_selector('#code')
        assert page.locator('#code').inner_text()=='TEST-ONLY-DEMO'
        check_width()
        state.update(configured=True,stored=True,connected=True,enabled=True,
             models=[{'label':'Тестовая модель','id':'fixture'}],model='fixture',revision=2,expires=1893456000,verified=1786724000,
             usage={'limit':160,'used':12,'retryAt':None})
        page.click('#refresh')
        page.wait_for_selector('#receiptPanel')
        assert not any(c.endswith('/receipt') for c in calls)
        page.click('#receiptPanel summary')
        page.wait_for_selector('#receiptFacts')
        assert page.locator('#receiptCards').inner_text()=='2'
        check_width()
        page.click('#receiptRefresh')
        page.wait_for_function('()=>!document.querySelector("#receiptFacts").hidden')
        page.click('#receiptPanel summary')
        page.wait_for_function('()=>document.querySelector("#receiptFacts").hidden')
        assert '12 из 160' in page.locator('#budget').inner_text()
        state['usage'].update(used=160)
        page.click('#refresh')
        page.wait_for_function('()=>document.querySelector("#budget").textContent.includes("исчерпан")')
        assert page.locator('#pause').is_enabled()
        assert page.locator('#verify').is_disabled()
        check_width()
        assert 'выключена' in page.locator('#channels').inner_text()
        page.click('#dress summary')
        assert 'ошибок 1' in page.locator('#recent').inner_text()
        check_width()
        assert not errors,errors
        assert sum(c.endswith('/receipt') for c in calls)==2
        page.close()
        print('PASS Chromium',width,'CSS px, compiled owner page, CSP, pairing UI, manual receipt, clear, quota display and pause. Synthetic endpoints')
    browser.close()
