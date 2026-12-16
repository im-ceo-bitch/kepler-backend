//! Fixed-origin Travelpayouts transport. No live calls from preview or CI.
use crate::PRODUCTION_READY;
use futures_util::future::{select,Either};
use kepler_flight::aviasales::{offers,GroupedEnvelope,Query,View};
use serde_json::{json,Value};
use std::time::Duration;
use worker::{AbortController,Delay,Env,Fetch,Headers,Method,Request,RequestInit,RequestRedirect,Response,Result};

const TOKEN_MISSING:&str="TRAVELPAYOUTS_API_TOKEN is not configured";
const REQUEST_FAILED:&str="AVIASALES_DATA_REQUEST_FAILED";
fn error(status:u16,message:&str)->Result<Response>{Ok(Response::from_json(&json!({"ok":false,"error":message}))?.with_status(status))}
pub fn is_path(path:&str)->bool{path=="/api/package/flights/data"}

// Same header and fixed URL as legacy; bound response size and abort time.
// Do not include arbitrary upstream error bodies (could contain credentials).
async fn fetch_payload(url:&str,token:&str)->std::result::Result<Vec<u8>,String>{
    fn request(url:&str,token:&str)->Result<Request>{
        let headers=Headers::new();
        headers.set("Accept","application/json")?;
        headers.set("X-Access-Token",token)?;
        headers.set("User-Agent","iumrah-package-engine/aviasales-data-v1")?;
        let mut init=RequestInit::new();init.with_method(Method::Get).with_headers(headers).with_redirect(RequestRedirect::Error);
        Request::new_with_init(url,&init)
    }
    let request=request(url,token).map_err(|_|REQUEST_FAILED.to_owned())?;
    let controller=AbortController::default();let signal=controller.signal();
    let work=Box::pin(async {
        let mut response=Fetch::Request(request).send_with_signal(&signal).await.map_err(|_|REQUEST_FAILED.to_owned())?;
        let status=response.status_code();
        if !(200..300).contains(&status){return Err(format!("TRAVELPAYOUTS_{status}"));}
        if response.headers().get("content-length").ok().flatten().and_then(|v|v.parse::<usize>().ok()).is_some_and(|n|n>2_097_152){return Err(REQUEST_FAILED.into());}
        let bytes=response.bytes().await.map_err(|_|REQUEST_FAILED.to_owned())?;
        if bytes.len()>2_097_152{return Err(REQUEST_FAILED.into());}
        Ok(bytes)
    });
    let timer=Box::pin(Delay::from(Duration::from_secs(8)));
    let outcome=match select(work,timer).await{
        Either::Left((result,_))=>result,
        Either::Right((_,pending))=>{controller.abort();drop(pending);Err(REQUEST_FAILED.into())}
    };
    outcome
}
async fn payload(url:&str,token:&str,fixtures:Option<&Value>,index:usize)->std::result::Result<Vec<u8>,String>{
    if let Some(fixtures)=fixtures{
        // Local CI only. Exact URL match ensures query parity and no real HTTP.
        let entry=&fixtures[index];
        if entry["url"].as_str()!=Some(url){return Err(REQUEST_FAILED.into());}
        return entry["body"].as_str().map(|s|s.as_bytes().to_vec()).ok_or_else(||REQUEST_FAILED.into());
    }
    fetch_payload(url,token).await
}
fn upstream_error(value:&Value,token:&str)->String{
    // The upstream application's structured error is part of its public API;
    // bound its length and never propagate the token or a raw HTTP response.
    let message=value.as_str().unwrap_or("AVIASALES_DATA_ERROR");
    let sanitized=if token.is_empty(){message.to_owned()}else{message.replace(token,"[redacted]")};
    sanitized.chars().take(220).collect()
}
pub async fn dispatch(req:&Request,env:&Env)->Result<Response>{
    if req.method().to_string()!="GET"{let mut r=error(405,"METHOD_NOT_ALLOWED")?;r.headers_mut().set("allow","GET")?;return Ok(r);}
    let live=PRODUCTION_READY&&env.var("KEPLER_FLIGHT_PROVIDER_MODE").ok().map(|v|v.to_string()).as_deref()==Some("live-v1");
    let fixtures=if !PRODUCTION_READY&&env.var("KEPLER_FLIGHT_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()==Some("local-fixtures-v1"){
        env.var("KEPLER_AVIASALES_FIXTURE_PAYLOAD").ok().and_then(|v|serde_json::from_str::<Value>(&v.to_string()).ok()).filter(Value::is_array)
    }else{None};
    let token=if live{env.secret("TRAVELPAYOUTS_API_TOKEN").ok().map(|v|v.to_string().trim().to_owned()).unwrap_or_default()}else{String::new()};
    if token.is_empty()&&fixtures.is_none(){return error(503,TOKEN_MISSING);}
    let params=req.url()?.query_pairs().map(|(k,v)|(k.into_owned(),v.into_owned())).collect::<Vec<_>>();
    let q=match Query::parse(&params){Ok(q)=>q,Err(code)=>return error(400,code)};
    let bytes=match payload(&q.upstream(false),&token,fixtures.as_ref(),0).await{Ok(bytes)=>bytes,Err(code)=>return error(502,&code)};
    let (currency,rows)=if q.view==View::Calendar{
        let Ok(envelope)=GroupedEnvelope::parse(&bytes)else{return error(502,REQUEST_FAILED)};
        if envelope.success==Some(false){return error(502,&upstream_error(&envelope.error,&token));}
        let mut calendar=envelope.calendar(&q);
        if calendar.sparse(){
            if let Ok(month)=payload(&q.upstream(true),&token,fixtures.as_ref(),1).await{
                if let Ok(month)=serde_json::from_slice::<Value>(&month){calendar.merge_month(&q,&month);}
            }
        }
        (envelope.currency,calendar.rows())
    }else{
        let Ok(response)=serde_json::from_slice::<Value>(&bytes)else{return error(502,REQUEST_FAILED)};
        if response["success"]==false{return error(502,&upstream_error(&response["error"],&token));}
        (response["currency"].clone(),offers(&response))
    };
    let now=js_sys::Date::new_0().to_iso_string().as_string().ok_or_else(||worker::Error::RustError("clock unavailable".into()))?;
    let mut response=Response::from_json(&q.response(&currency,rows,&now))?;
    if live{response.headers_mut().set("cache-control",q.cache_control())?;}
    Ok(response)
}
