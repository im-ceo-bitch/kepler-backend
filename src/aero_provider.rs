//! Rust AeroDataBox transport. Dormant until the production gate and a separate
//! provider rollout switch are both approved. Never run during fixture CI.
use std::time::Duration;
use futures_util::future::{select,Either};
use kepler_flight::{daily_limit,provider_cooldown,DetailQuery,QUOTA_RESERVE,QUOTA_COOLDOWN};
use serde::Deserialize;
use serde_json::Value;
use wasm_bindgen::JsValue;
use worker::{AbortController,Delay,Env,Fetch,Headers,Method,Request,RequestInit,RequestRedirect,Result};

struct Credential {slot:&'static str,key:String,limit:u32}
#[derive(Deserialize)]struct Reserved {requests:u32}
struct ProviderReply{status:u16,headers:Vec<(String,String)>,payload:Option<Value>}
fn credential(env:&Env,slot:&'static str,key_name:&str,limit_name:&str)->Option<Credential>{
    let key=env.secret(key_name).ok()?.to_string().trim().to_owned();
    if key.is_empty(){return None;}
    let limit=env.var(limit_name).ok().map(|v|v.to_string());
    Some(Credential{slot,key,limit:daily_limit(limit.as_deref())?})
}
fn credentials(env:&Env)->Vec<Credential>{
    let p=credential(env,"primary","AERODATABOX_RAPIDAPI_KEY","AERODATABOX_DAILY_REQUEST_LIMIT");
    let b=credential(env,"backup","AERODATABOX_RAPIDAPI_KEY_BACKUP","AERODATABOX_BACKUP_DAILY_REQUEST_LIMIT");
    let primary_raw=env.secret("AERODATABOX_RAPIDAPI_KEY").ok().map(|v|v.to_string().trim().to_owned());
    let b=b.filter(|b|primary_raw.as_ref().is_none_or(|p|p!=&b.key));
    [p,b].into_iter().flatten().collect()
}
async fn fetch_provider(q:&DetailQuery,c:&Credential,timeout:u64)->Result<ProviderReply>{
    let headers=Headers::new();headers.set("X-RapidAPI-Key",&c.key)?;headers.set("X-RapidAPI-Host","aerodatabox.p.rapidapi.com")?;headers.set("Accept","application/json")?;
    let mut init=RequestInit::new();init.with_method(Method::Get).with_headers(headers).with_redirect(RequestRedirect::Error);
    let request=Request::new_with_init(&q.provider_url(),&init)?;
    let controller=AbortController::default();let signal=controller.signal();
    let work=Box::pin(async {
        let mut res=Fetch::Request(request).send_with_signal(&signal).await?;
        let status=res.status_code();let mut headers=Vec::new();
        for key in ["x-ratelimit-requests-remaining","x-ratelimit-requests-reset","x-rate-limit-rapid-free-plans-hard-limit-remaining","x-rate-limit-rapid-free-plans-hard-limit-reset","retry-after","x-ratelimit-reset"]{
            if let Some(v)=res.headers().get(key)?{headers.push((key.to_owned(),v));}
        }
        let payload=if (200..300).contains(&status)&&status!=204 {
            if res.headers().get("content-length")?.and_then(|v|v.parse::<usize>().ok()).is_some_and(|v|v>2_097_152){return Err(worker::Error::RustError("provider body too large".into()));}
            let bytes=res.bytes().await?;if bytes.len()>2_097_152{return Err(worker::Error::RustError("provider body too large".into()));}
            Some(serde_json::from_slice::<Value>(&bytes).map_err(|_|worker::Error::RustError("provider JSON invalid".into()))?)
        }else{None};
        Ok(ProviderReply{status,headers,payload})
    });
    let timer=Box::pin(Delay::from(Duration::from_millis(timeout)));
    // Keep the select temporary inside a statement so the pending future is
    // dropped before its borrowed AbortSignal (Rust 2021, E0597).
    let outcome = match select(work,timer).await {
        Either::Left((result,_))=>result,
        Either::Right((_,pending))=>{controller.abort();drop(pending);Err(worker::Error::RustError("provider timeout".into()))}
    };
    outcome
}
/// No credential values, provider URLs or errors are logged or returned.
/// D1 ledger names/keys match the unified legacy engine, to prevent duplicate budgets.
pub async fn request_detail(env:&Env,q:&DetailQuery)->std::result::Result<Value,&'static str>{
    // Double gate: current code cannot send paid requests even if env is misconfigured.
    if !crate::PRODUCTION_READY||env.var("KEPLER_FLIGHT_PROVIDER_MODE").ok().map(|v|v.to_string()).as_deref()!=Some("live-v1"){return Err("not_configured");}
    let credentials=credentials(env);if credentials.is_empty(){return Err("not_configured");}
    let db=env.d1("HOTELS_DB").map_err(|_|"not_configured")?;
    let deadline=js_sys::Date::now()+12000.0;let mut reason="quota_exhausted";
    for c in credentials{
        let now=js_sys::Date::now();if deadline-now<500.0{break;}
        let date=js_sys::Date::new(&JsValue::from_f64(now)).to_iso_string().as_string().ok_or("request_failed")?;
        let day=if c.slot=="primary"{date[..10].to_owned()}else{format!("{}:backup",&date[..10])};
        let reserve=db.prepare(QUOTA_RESERVE).bind(&[JsValue::from_str(&day),JsValue::from_f64(f64::from(c.limit)),JsValue::from_str(c.slot),JsValue::from_f64(now)]).map_err(|_|"request_failed")?.first::<Reserved>(None).await.map_err(|_|"request_failed")?;
        let Some(reserve)=reserve else{continue};if reserve.requests==0||reserve.requests>c.limit{return Err("request_failed");}
        let remaining=deadline-js_sys::Date::now();if remaining<1.0{break;}
        let reply=fetch_provider(q,&c,remaining.min(8000.0) as u64).await.map_err(|_|"request_failed")?;
        let observed=js_sys::Date::now();let cooldown=provider_cooldown(reply.status,&reply.headers,observed as i64);
        if cooldown>0{db.prepare(QUOTA_COOLDOWN).bind(&[JsValue::from_str(c.slot),JsValue::from_f64(observed+cooldown as f64*1000.0)]).map_err(|_|"request_failed")?.run().await.map_err(|_|"request_failed")?;}
        match reply.status {
            204|404=>return Err("no_match"),
            200..=299=>return reply.payload.ok_or("request_failed"),
            402|429=>{reason="provider_quota";},
            401|403=>{reason="provider_error";},
            _=>return Err("provider_error"),
        }
    }
    Err(reason)
}
