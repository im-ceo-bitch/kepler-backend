"""Test-only workerd wrapper, created in an isolated local runner directory.

No test hooks in the deployed Worker. All outbound HTTP is intercepted, including
unrecognized hosts. OTP capture is in memory, read once, and never printed.
"""
import json
import os
from pathlib import Path


def install(tmp, config):
    tmp = Path(tmp).resolve()
    if config.get("routes") or config.get("build") or not config.get("d1_databases") or any(
        not item.get("database_id", "").startswith("00000000-0000-4000-8000-")
        for item in config["d1_databases"]
    ):
        raise ValueError("Use only the isolated local smoke configuration")
    config.update(workers_dev=False, preview_urls=False)
    target = Path(config["main"]).resolve(strict=True)
    wrapper = tmp / "master04-local-only.mjs"
    relative = "./" + os.path.relpath(target, tmp)
    kepler = Path(__file__).with_name("master08_kepler_fixture.mjs").read_text()
    partner = Path(__file__).with_name("master09_partner_fixture.mjs").read_text()
    wrapper.write_text((partner+"\n"+kepler+"\n"+_MODULE).replace('"__APP__"', json.dumps(relative)), encoding="utf-8")
    config["main"] = str(wrapper)


_MODULE = r"""
import worker from "__APP__";
let code = null;
// Simulate calendar progress for the dated synthetic trip only. Advance neither
// session expiry nor the OTP/consent clocks. The production Worker has no clock
// parameter. This wrapper runs exclusively in the temporary local test process.
let tripDay = null;
function withTripCalendar(env) {
  const key = env.HOTELS_DB ? 'HOTELS_DB' : 'BUSINESS_DB';
  const db=env[key];
  const local=new Proxy(db, {
    get(target,prop) {
      if (prop==='constructor') return target.constructor;
      if (prop==='prepare') return sql=>{
        if (sql.includes(' AS today,') && sql.includes('kb_departure_stage')) {
          sql=sql.replaceAll('(unixepoch()+10800)/86400',String(tripDay));
        }
        return target.prepare(sql);
      };
      const value=target[prop];
      return typeof value==='function'?value.bind(target):value;
    }
  });
  return {...env,[key]:local};
}
let paymentsConfig=null;
const orgs = new Set();
const ids = new Set();
const sent = {sms:0, email:0, codes:0, documents:0, duplicates:0, invalid:0, whatsapp:0, telegram:0, whatsappDocs:0, telegramDocs:0};
const fail = () => {
  sent.invalid++;
  return Response.json({error:'local_provider_blocked'}, {status:403});
};
const capture = async (input, init) => {
  const req = input instanceof Request ? input : new Request(input, init);
  if (req.url.startsWith("https://payments-staging.iumrah.app/")) return partnerFetch(req);
  if (req.url.startsWith("https://payments-sandbox.iumrah.app/")) return keplerFetch(req);
  if (req.url==='https://graph.facebook.com/v26.0/991122334455/messages') {
    const b=await req.json(), t=b.template;
    if(req.method!=='POST'||req.headers.get('authorization')!=='Bearer whatsapp-test-only'
       ||b.to!=='998901234567'||b.messaging_product!=='whatsapp'||t?.language?.code!=='ru'
       ||!['test_trip','test_document'].includes(t.name)||t.components?.length!==1) return fail();
    const params=t.components[0].parameters;
    if(params?.length!==1 || !/^https:\/\/iumrah\.app\/connect#invite=[A-Za-z0-9_-]{43}$/.test(params[0].text)) return fail();
    if(t.name==='test_document')sent.whatsappDocs++;else sent.whatsapp++;
    return Response.json({messages:[{id:'wamid.test'+(sent.whatsapp+sent.whatsappDocs)}]});
  }
  if (req.url==='https://api.telegram.org/bot123456789:fixture_telegram_test_only_123456789/sendMessage') {
    const b=await req.json();
    if(req.method!=='POST'||Number(b.chat_id)!==345678||b.protect_content!==true||
       b.link_preview_options?.is_disabled!==true||/TEST000|99890|Tester|example\.invalid|Aziz/.test(b.text))return fail();
    if(/документ/i.test(b.text))sent.telegramDocs++;else sent.telegram++;
    return Response.json({ok:true,result:{chat:{id:345678},message_id:sent.telegram+sent.telegramDocs}});
  }
  const sms = req.url.startsWith('https://devsms.uz/api/v1/sms');
  const endpoint = sms ? 'https://devsms.uz/api/v1/sms' : 'https://api.resend.com/emails';
  if (req.headers.get('authorization') !== 'Bearer fixture-master04-only') return fail();
  if (req.method === 'GET' && req.url.startsWith(endpoint+'/')) {
    const id = req.url.slice(endpoint.length+1);
    if (!/^[a-zA-Z0-9-]+$/.test(id)) return fail();
    return Response.json(sms ? {success:true,data:{id:Number(id),status:'delivered'}}
      : {id,last_event:'delivered'});
  }
  if (req.method !== 'POST' || req.url !== endpoint) return fail();
  const attempt=req.headers.get('idempotency-key');
  if (!attempt || !/^[a-f0-9-]{36}$/.test(attempt)) return fail();
  if (ids.has(attempt)) {sent.duplicates++; return fail()}
  ids.add(attempt);
  const body=await req.json();
  const text=sms ? body.message : body.text;
  if (!text || (sms ? !/^\d+$/.test(body.phone) : body.to?.length!==1)) return fail();
  const match=text.match(/Код доступа к поездке (\d{6})\./);
  if (match) {
    if (text.includes('invite=')) return fail();
    code=match[1];
    sent.codes++;
  } else {
    if (!/https:\/\/iumrah\.app\/connect#invite=[A-Za-z0-9_-]{43}(?:\s|$)/.test(text)) return fail();
    if (text.includes('Документы поездки обновлены')) {
      sent.documents++;
    } else {
      if (!/Стоимость \d+\.\d\d USD\. Оплачено \d+\.\d\d USD\. Остаток \d+\.\d\d USD\./.test(text)) return fail();
      sent[sms?'sms':'email']++;
    }
  }
  return Response.json(sms ? {success:true,data:{id:1000+ids.size,status:'sent'}} : {id:crypto.randomUUID()});
};
globalThis.fetch=capture;
if (globalThis.fetch!==capture) throw Error('Provider interception required');
const scoped = env => ({...env,
  KEPLER_CONNECT_CONFIG:JSON.stringify({mode:'ready-v1',background:true,orgs:[...orgs],
    whatsapp_template:'test_trip',whatsapp_document_template:'test_document',
    whatsapp_phone_id:'991122334455',whatsapp_language:'ru',telegram_bot:'iumrah_local_test_bot',
    sms_template_id:1,otp_sms_template_id:2,document_sms_template_id:3}),
  KEPLER_CONNECT_WHATSAPP_TOKEN:'whatsapp-test-only',
  KEPLER_CONNECT_TELEGRAM_TOKEN:'123456789:fixture_telegram_test_only_123456789',
  KEPLER_CONNECT_TELEGRAM_SECRET:'test_only_telegram_webhook_secret_0123456789',
  KEPLER_CONNECT_WHATSAPP_APP_SECRET:'test_only_meta_app_secret_0123456789',
  KEPLER_CONNECT_WHATSAPP_VERIFY:'test_only_meta_verify_token_0123456789',
  RESEND_API_KEY:'fixture-master04-only',DEVSMS_API_TOKEN:'fixture-master04-only'});
export default {
  async fetch(req,env,ctx) {
    const u=new URL(req.url);
    if (u.hostname!=='127.0.0.1' || u.protocol!=='http:' || globalThis.fetch!==capture) return fail();
    const path=u.pathname;
    if(path==="/__test/pay09" && req.method==="POST"){
      const input=await req.json(), reply=partnerFixture(input);
      if(input.mode==='reset'){
        const db=env.HOTELS_DB || env.BUSINESS_DB;
        await db.prepare('INSERT INTO kb_payout_sandbox(org,tenant,enabled) VALUES(?,?,1) ON CONFLICT(org) DO NOTHING').bind(input.org,reply.tenant).run();
      }
      return Response.json(reply);
    }
    if(partnerConfig09 && (path.endsWith('/payables') || path.endsWith('/fulfillment')))
       env={...env,KEPLER_SUPPLIER_PAY_CONFIG:JSON.stringify(partnerConfig09)};
    if(path==="/__test/pay08" && req.method==="POST"){
      const {mode}=await req.json();
      if(mode==="reset"){
        const db=env.HOTELS_DB || env.BUSINESS_DB;
        const org=await db.prepare("SELECT id,owner FROM kb_org WHERE slug='native-travel'").first();
        const group=fixture08ID(70),sale=fixture08ID(71);
        const config=sandboxConfig(org.id,group,1,150000);
        await db.batch([
          db.prepare("INSERT INTO kb_collection_sandbox(org,tenant,enabled) VALUES (?,?,1)").bind(org.id,config.tenant),
          db.prepare("INSERT INTO kb_active_sale(org,id,actor,group_id,group_revision,product_id,title,category,start_day,deadline_day,party,unit_minor,capacity,state) VALUES(?,?,?,?,1,'fixture','Comfort','Comfort',24000,23990,3,150000,50,'reserved')").bind(org.id,sale,org.owner,group),
          db.prepare("INSERT INTO kb_fin_event(org,id,actor,kind,amount,sale,group_id,target,note,fingerprint) VALUES(?,?,?,'collect',300000,?,?,?,'','test')").bind(org.id,fixture08ID(72),org.owner,sale,group,org.owner),
          db.prepare("INSERT INTO kb_cash_book(org,id,currency,native_minor) VALUES(?,?,'USD',300000)").bind(org.id,fixture08ID(72))
        ]);
        paymentsConfig=JSON.stringify(config);
      }
      return Response.json(keplerFixture(mode));
    }
    if(paymentsConfig && (path.includes('/collections/') || path.endsWith('/v1/pay')))
       env={...env,KEPLER_BUSINESS_PAY_CONFIG:paymentsConfig};
    if(path==='/__test/protected-sales' && req.method==='GET') {
      const db=env.HOTELS_DB || env.BUSINESS_DB;
      const row=await db.prepare(`SELECT
        (SELECT count(*) FROM kb_active_sale WHERE contact IS NOT NULL AND contact GLOB 'v1:*:*' AND instr(contact,'family@example.invalid')=0) AS contacts,
        (SELECT count(*) FROM kb_active_traveler WHERE data GLOB 'v1:*:*' AND instr(data,'TEST000')=0) AS travelers,
        (SELECT count(*) FROM kb_active_pdf WHERE ciphertext GLOB 'v2:*:*' AND instr(ciphertext,'JVBERi0')=0) AS scans`).first();
      return Response.json({ok:row.contacts===1 && row.travelers===3 && row.scans===4});
    }
    if(path==='/__test/pilot' && req.method==='POST') {
      const db=env.HOTELS_DB || env.BUSINESS_DB;
      const {revoked}=await req.json();
      await db.prepare('UPDATE kb_pilot_scope SET revoked=?').bind(revoked?1:0).run();
      return Response.json({ok:true});
    }
    if(path==='/__test/supplier-fixture' && req.method==='POST') {
      const {uid,verify}=await req.json();
      const db=env.HOTELS_DB || env.BUSINESS_DB;
      if (!verify) {
        // Separate company in the same holding, same representative.
        await db.prepare('INSERT INTO kb_org(id,owner,request_key,initial_hash,name,slug) VALUES (?,?,?,?,?,?)')
          .bind('fixture-third',uid,'supplier-smoke-third','fixture','Test third','test-third').run();
      } else {
        await db.prepare(`INSERT INTO kb_company_verification(org,status)
          SELECT id,'verified' FROM kb_org WHERE slug IN ('native-travel','test-hotel','test-third')
          ON CONFLICT(org) DO UPDATE SET status=excluded.status`).run();
        await db.prepare(`INSERT OR IGNORE INTO kb_pilot_scope
          SELECT 'UZ',a.id,s.id,c.value,m.value,unixepoch()-1,unixepoch()+3500,lower(hex(randomblob(32))),0
          FROM kb_org a CROSS JOIN kb_org s CROSS JOIN json_each('["hotel","flight","visa","transfer","guide","meal","ziyarat","other"]') c
          CROSS JOIN json_each('["manual","hybrid","iumrah"]') m
          WHERE a.slug='native-travel' AND s.slug IN ('test-hotel','test-third')`).run();
      }
      return Response.json({ok:true});
    }
    if(path==='/__test/departure-clock' && req.method==='POST') {
      const {day}=await req.json();
      if(day!==null && (!Number.isInteger(day) || day<1 || day>100000)) return fail();
      tripDay=day;
      return Response.json({ok:true});
    }
    if(tripDay!==null && path.includes('/departure-close/')) env=withTripCalendar(env);
    if(path==='/__test/code' && req.method==='GET') {
      const value=code; code=null;
      return Response.json({code:value},{headers:{'cache-control':'no-store'}});
    }
    if(path==='/__test/advance-proof' && req.method==='POST') {
      // Simulate cooldown on the synthetic first device only.
      const db=env.HOTELS_DB || env.BUSINESS_DB;
      await db.prepare("UPDATE kb_trip_proof SET created=created-61 WHERE slot=1 AND created>unixepoch()-60").run();
      return Response.json({ok:true});
    }
    if(path==='/__test/due-docs' && req.method==='POST') {
      // Move only the synthetic batch's clock. Never ship the wrapper.
      const db=env.HOTELS_DB || env.BUSINESS_DB;
      await db.prepare("UPDATE kb_connect_job SET due=unixepoch() WHERE topic='document' AND state='pending'").run();
      await db.prepare("UPDATE kb_messenger_job SET due=unixepoch() WHERE topic='document' AND state='pending'").run();
      return Response.json({ok:true});
    }
    if(path==='/__test/tick') {
      const scope=scoped(env);
      const event={cron:'* * * * *',scheduledTime:Date.now(),noRetry(){}};
      const waiting=[];
      const schedule={waitUntil(job){waiting.push(job)}};
      if(typeof worker==='function') await new worker(schedule,scope).scheduled(event);
      else await worker.scheduled(event,scope,schedule);
      for(const job of waiting) await job;
      return Response.json({ok:sent.duplicates===0 && sent.invalid===0,...sent});
    }
    const connect=path.match(/^\/api\/business\/v1\/organizations\/([^/]+)\/active-sales\/[^/]+\/connect(\/.*)?$/);
    if(connect && connect[2]==='/finish' && req.method==='POST') orgs.add(decodeURIComponent(connect[1]));
    if(req.method==='GET' && path.includes('/active-sales/') && req.headers.get('X-Local-Vault')==='different') {
      const wrong={...env,KEPLER_ACTIVE_SALE_DOC_KEY:'cd'.repeat(32)};
      return typeof worker==='function' ? new worker(ctx,wrong).fetch(req) : worker.fetch(req,wrong,ctx);
    }
    const scope=connect || path.startsWith('/api/business/v1/notifications/') || path.startsWith('/api/business/v1/trip-access/') || path==='/connect' ? scoped(env) : env;
    // Simulate a company with WhatsApp configured but no verification channel.
    if(connect && req.method==='GET' && req.headers.get('x-test-only-wa')==='1') {
      delete scope.RESEND_API_KEY;
      delete scope.DEVSMS_API_TOKEN;
    }
    return typeof worker==='function' ? new worker(ctx,scope).fetch(req) : worker.fetch(req,scope,ctx);
  }
};
"""
