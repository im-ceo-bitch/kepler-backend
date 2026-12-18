//! Cloudflare adapter for public services. External calls are opt-in on preview.
use crate::public_services::{self as services, AdvisorKind, ApiError, Kind, Plan};
use futures_util::{future::{select, Either}, StreamExt};
use serde_json::{json, Map, Value};
use std::time::Duration;
use worker::{AbortController, Delay, Env, Fetch, Headers, Method, Request, RequestInit, RequestRedirect, Response, Result};

// Public RLS-restricted anon key from the original Business provider. Not a service role key.
const PUBLIC_ANON_KEY: &str = include_str!("advisor_public_anon.txt");
const JSON_LIMIT: usize = 8 * 1024 * 1024;
const UNAVAILABLE: ApiError = ApiError(502,"UPSTREAM_UNAVAILABLE");
fn live_enabled(env: &Env) -> bool {
    crate::PRODUCTION_READY || env.var("KEPLER_PUBLIC_SERVICES_MODE").ok().map(|v|v.to_string()).as_deref() == Some("live-v1")
}
fn headers(response: &mut Response, content_type: &str, ttl: u32) -> Result<()> {
    let h = response.headers_mut();
    h.set("content-type",content_type)?;
    h.set("cache-control",&if ttl==0 { "no-store".into() } else { format!("public, max-age={ttl}") })?;
    h.set("x-content-type-options","nosniff")?;
    h.set("access-control-allow-origin","*")?;
    if !crate::PRODUCTION_READY { h.set("x-robots-tag","noindex, nofollow")?; h.set("x-kepler-environment","preview")?; }
    Ok(())
}
fn json_reply(body: Value, status: u16, ttl: u32) -> Result<Response> {
    let mut r = Response::from_json(&body)?.with_status(status);
    headers(&mut r,"application/json; charset=utf-8",ttl)?;
    Ok(r)
}
fn error(e: ApiError) -> Result<Response> { json_reply(json!({"ok":false,"error":e.1}),e.0,0) }
struct Payload { content_type: String, bytes: Vec<u8> }
async fn fetch(url: &str, audio: bool, key: Option<&str>, timeout_ms: u64) -> std::result::Result<Payload,ApiError> {
    let h=Headers::new();
    h.set("accept",if audio { "audio/*" } else { "application/json" }).map_err(|_|UNAVAILABLE)?;
    if let Some(key)=key {
        h.set("apikey",key).map_err(|_|UNAVAILABLE)?;
        h.set("authorization",&format!("Bearer {key}")).map_err(|_|UNAVAILABLE)?;
    } else { h.set("user-agent","iumrah-backend/1.0 (https://iumrah.app; support@iumrah.app)").map_err(|_|UNAVAILABLE)?; }
    let mut init=RequestInit::new();
    init.with_method(Method::Get).with_headers(h).with_redirect(RequestRedirect::Error);
    let request=Request::new_with_init(url,&init).map_err(|_|UNAVAILABLE)?;
    let controller=AbortController::default();
    let signal=controller.signal();
    let work=Box::pin(async {
        let mut response=Fetch::Request(request).send_with_signal(&signal).await.map_err(|_|UNAVAILABLE)?;
        if !(200..300).contains(&response.status_code()) { return Err(UNAVAILABLE); }
        let ct=response.headers().get("content-type").map_err(|_|UNAVAILABLE)?.unwrap_or_default();
        let content_type=if audio { services::audio_content_type(&ct).ok_or(ApiError(502,"INVALID_UPSTREAM_AUDIO"))? } else { "application/json".into() };
        let limit=if audio { services::MAX_AUDIO_BYTES } else { JSON_LIMIT };
        let too_large=if audio { ApiError(502,"AUDIO_TOO_LARGE") } else { UNAVAILABLE };
        if response.headers().get("content-length").map_err(|_|UNAVAILABLE)?.and_then(|v|v.parse::<usize>().ok()).is_some_and(|n|n>limit) { return Err(too_large); }
        // Enforce the limit even for chunked or misreported provider responses.
        let mut stream=Box::pin(response.stream().map_err(|_|UNAVAILABLE)?);
        let mut bytes=Vec::new();
        while let Some(chunk)=stream.next().await {
            let chunk=chunk.map_err(|_|UNAVAILABLE)?;
            if chunk.len()>limit.saturating_sub(bytes.len()) { return Err(too_large); }
            bytes.extend_from_slice(&chunk);
        }
        Ok(Payload{content_type,bytes})
    });
    let timer=Box::pin(Delay::from(Duration::from_millis(timeout_ms)));
    let outcome=match select(work,timer).await {
        Either::Left((result,_))=>result,
        Either::Right((_,pending))=>{controller.abort();drop(pending);Err(UNAVAILABLE)}
    };
    outcome
}
async fn live_advisor(env: &Env,lang: &str,kind: AdvisorKind) -> Map<String,Value> {
    if !live_enabled(env) || !services::live_language(lang) { return Map::new(); }
    let key=env.secret("UMRAH_ADVISOR_SUPABASE_ANON_KEY").ok().map(|v|v.to_string())
        .or_else(||env.var("UMRAH_ADVISOR_SUPABASE_ANON_KEY").ok().map(|v|v.to_string()))
        .filter(|v|!v.is_empty()).unwrap_or_else(||PUBLIC_ANON_KEY.trim().into());
    for table in kind.tables() {
        let Ok(mut url)=url::Url::parse(&format!("{}/rest/v1/{table}",services::ORIGIN)) else { continue; };
        url.query_pairs_mut().append_pair("select",kind.select()).append_pair("lang",&format!("eq.{lang}"));
        let Ok(payload)=fetch(url.as_str(),false,Some(&key),3000).await else { continue; };
        let Ok(rows)=serde_json::from_slice::<Value>(&payload.bytes) else { continue; };
        let out=services::filtered_live(kind,&rows);
        if !out.is_empty() { return out; }
    }
    Map::new()
}
async fn upstream(env: &Env,kind: Kind,url: &str) -> Result<Response> {
    if !live_enabled(env) { return error(UNAVAILABLE); }
    let payload=match fetch(url,kind==Kind::Audio,None,12000).await { Ok(v)=>v,Err(e)=>return error(e) };
    if kind==Kind::Audio {
        let mut r=Response::from_bytes(payload.bytes)?;
        headers(&mut r,&payload.content_type,kind.ttl())?;
        return Ok(r);
    }
    let Ok(data)=serde_json::from_slice::<Value>(&payload.bytes) else { return error(UNAVAILABLE); };
    if !services::valid_upstream(kind,&data) { return error(ApiError(502,"INVALID_UPSTREAM_DATA")); }
    json_reply(data,200,kind.ttl())
}
pub fn is_path(path: &str) -> bool { path=="/api/services" || path.starts_with("/api/services/") }
pub async fn dispatch(req: &Request,env: &Env) -> Result<Response> {
    let url=req.url()?;
    let plan=match services::plan(&req.method().to_string(),&url) { Ok(p)=>p,Err(e)=>return error(e) };
    match plan {
        Plan::Health=>json_reply(services::health(),200,0),
        Plan::Fetch(kind,url)=>upstream(env,kind,&url).await,
        Plan::Advisor(kind,lang)=>{
            let live=live_advisor(env,&lang,kind).await;
            json_reply(services::entries(kind,&lang,live),200,300)
        },
        Plan::Audio(lang,key)=>{
            let live=live_advisor(env,&lang,AdvisorKind::Audio).await;
            let Some(source)=services::audio_source(&lang,&key,live) else { return error(ApiError(404,"AUDIO_NOT_FOUND")); };
            upstream(env,Kind::Audio,&source).await
        }
    }
}
