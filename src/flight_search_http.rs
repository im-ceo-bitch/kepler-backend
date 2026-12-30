//! Customer IGNAV search: original broad query, verified provider results,
//! existing D1 cache/calendar/usage tables and an owned, renewable search lock.
//! Standalone mode uses server credentials and never consumes fixture payloads.
use crate::PRODUCTION_READY;
use futures_util::future::{select,Either};
use kepler_flight::{ignav,search_cache::{cached_response,search_identity}};
use kepler_identity::sha256_hex;
use serde_json::{json,Value};
use std::time::Duration;
use wasm_bindgen::JsValue;
use worker::{AbortController,D1Database,Delay,Env,Fetch,Headers,Method,Request,RequestInit,RequestRedirect,Response,Result};

pub const CACHE_READ: &str = "SELECT response_json,provider_observed_at,cached_at,fresh_until FROM flight_search_cache WHERE cache_key=?1 AND fresh_until>?2 AND outbound_date>=?3 LIMIT 1";
pub const CACHE_INVALID: &str = "DELETE FROM flight_search_cache WHERE cache_key=?1 AND response_json=?2 AND fresh_until=?3";
pub const ACQUIRE: &str = "INSERT INTO flight_search_locks(cache_key,expires_at) VALUES(?1,?2) ON CONFLICT(cache_key) DO UPDATE SET expires_at=excluded.expires_at WHERE flight_search_locks.expires_at<=?3 RETURNING expires_at";
pub const RENEW: &str = "UPDATE flight_search_locks SET expires_at=?1 WHERE cache_key=?2 AND expires_at=?3 AND expires_at>?4 RETURNING expires_at";
pub const RELEASE: &str = "DELETE FROM flight_search_locks WHERE cache_key=?1 AND expires_at=?2";
pub const USAGE: &str = "INSERT INTO ignav_api_usage_monthly(period,successful_requests,first_success_at,last_success_at,updated_at) VALUES(?1,1,?2,?2,?2) ON CONFLICT(period) DO UPDATE SET successful_requests=successful_requests+1,first_success_at=COALESCE(first_success_at,excluded.first_success_at),last_success_at=MAX(COALESCE(last_success_at,excluded.last_success_at),excluded.last_success_at),updated_at=MAX(updated_at,excluded.updated_at)";
pub const CACHE_WRITE: &str = "INSERT INTO flight_search_cache(cache_key,request_json,response_json,outbound_origin,outbound_destination,outbound_date,inbound_origin,inbound_destination,inbound_date,passenger_signature,cabin_class,provider_observed_at,cached_at,fresh_until,delete_after) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15) ON CONFLICT(cache_key) DO UPDATE SET response_json=excluded.response_json,provider_observed_at=excluded.provider_observed_at,cached_at=excluded.cached_at,fresh_until=excluded.fresh_until,delete_after=excluded.delete_after WHERE excluded.provider_observed_at>=flight_search_cache.provider_observed_at";
pub const CALENDAR_WRITE: &str = "INSERT INTO flight_calendar_fares(calendar_key,outbound_origin,outbound_destination,inbound_origin,inbound_destination,passenger_signature,cabin_class,outbound_date,inbound_date,min_total_fare,min_per_traveler_fare,currency,observed_at,updated_at,delete_after) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15) ON CONFLICT(calendar_key) DO UPDATE SET min_total_fare=excluded.min_total_fare,min_per_traveler_fare=excluded.min_per_traveler_fare,currency=excluded.currency,observed_at=excluded.observed_at,updated_at=excluded.updated_at,delete_after=excluded.delete_after WHERE excluded.observed_at>=flight_calendar_fares.observed_at";
const LOCK_MS:f64=35_000.0;
const CACHE_MS:f64=43_200_000.0;
fn s(v:&str)->JsValue{JsValue::from_str(v)}
fn field(v:&Value,key:&str)->JsValue{v[key].as_str().map_or(JsValue::NULL,s)}
fn str_field<'a>(v:&'a Value,key:&str)->&'a str{v[key].as_str().unwrap_or("")}
fn error(status:u16,code:&str)->Result<Response>{Ok(Response::from_json(&json!({"ok":false,"error":code}))?.with_status(status))}
pub(crate) fn upstream_error(status:u16)->Result<Response>{let retryable=matches!(status,0|424|503);Ok(Response::from_json(&json!({"ok":false,"error":"FLIGHT_SEARCH_UPSTREAM_FAILED","retryable":retryable,"upstream_status":if status==0{Value::Null}else{json!(status)}}))?.with_status(if retryable{503}else{502}))}
fn iso(ms:f64)->Result<String>{js_sys::Date::new(&JsValue::from_f64(ms)).to_iso_string().as_string().ok_or_else(||worker::Error::RustError("clock unavailable".into()))}
struct Search {identity:String,key:String,body:Value}
impl Search {
    fn parse(body:&Value,now:i64)->std::result::Result<Self,&'static str>{
        let identity=search_identity(body,now)?;let key=sha256_hex(&identity);
        let body=serde_json::from_str(&identity).map_err(|_|"INVALID_REQUEST")?;
        Ok(Self{identity,key,body})
    }
}
async fn cached(db:&D1Database,search:&Search)->Result<Option<Value>>{
    let ms=js_sys::Date::now();let now=iso(ms)?;
    let row=db.prepare(CACHE_READ).bind(&[s(&search.key),s(&now),s(&now[..10])])?.first::<Value>(None).await?;
    let Some(row)=row else{return Ok(None)};
    if let Some(result)=cached_response(&row,ms as i64){return Ok(Some(result));}
    // CAS: don't remove a fresh result written since this read.
    if let (Some(payload),Some(until))=(row["response_json"].as_str(),row["fresh_until"].as_str()){
        db.prepare(CACHE_INVALID).bind(&[s(&search.key),s(payload),s(until)])?.run().await?;
    }
    Ok(None)
}
async fn acquire(db:&D1Database,key:&str)->Result<Option<String>>{
    let ms=js_sys::Date::now();let now=iso(ms)?;let expiry=iso(ms+LOCK_MS)?;
    let row=db.prepare(ACQUIRE).bind(&[s(key),s(&expiry),s(&now)])?.first::<Value>(None).await?;
    Ok(row.and_then(|r|r["expires_at"].as_str().map(str::to_owned)))
}
async fn renew(db:&D1Database,key:&str,expiry:&mut String)->Result<bool>{
    let ms=js_sys::Date::now();let now=iso(ms)?;let next=iso(ms+LOCK_MS)?;
    let row=db.prepare(RENEW).bind(&[s(&next),s(key),s(expiry),s(&now)])?.first::<Value>(None).await?;
    if let Some(value)=row.and_then(|r|r["expires_at"].as_str().map(str::to_owned)){*expiry=value;Ok(true)}else{Ok(false)}
}
pub(crate) async fn usage(db:&D1Database,observed:&str)->Result<()> {
    db.prepare(USAGE).bind(&[s(&observed[..7]),s(observed)])?.run().await?;Ok(())
}
async fn store(db:&D1Database,search:&Search,payload:&Value,observed:&str)->Result<()> {
    let ms=js_sys::Date::now();let cached_at=iso(ms)?;let fresh_until=iso(ms+CACHE_MS)?;
    let body=&search.body;let outbound=&body["legs"][0];let inbound=&body["legs"][1];
    let date=str_field(outbound,"departure_date");let signature=ignav::passenger_signature(body);let cabin=str_field(body,"cabin_class");
    let response_json=payload.to_string();
    let mut statements=vec![db.prepare(CACHE_WRITE).bind(&[s(&search.key),s(&search.identity),s(&response_json),field(outbound,"origin"),field(outbound,"destination"),s(date),field(inbound,"origin"),field(inbound,"destination"),field(inbound,"departure_date"),s(&signature),s(cabin),s(observed),s(&cached_at),s(&fresh_until),s(date)])?];
    if let Some(fare)=ignav::calendar_fare(body,payload){
        let key=sha256_hex(&[str_field(outbound,"origin"),str_field(outbound,"destination"),str_field(inbound,"origin"),str_field(inbound,"destination"),&signature,cabin,date,str_field(inbound,"departure_date"),&fare.currency].join("|"));
        statements.push(db.prepare(CALENDAR_WRITE).bind(&[s(&key),field(outbound,"origin"),field(outbound,"destination"),field(inbound,"origin"),field(inbound,"destination"),s(&signature),s(cabin),s(date),field(inbound,"departure_date"),JsValue::from_f64(fare.total),JsValue::from_f64(fare.per_traveler),s(&fare.currency),s(observed),s(&cached_at),s(date)])?);
    }
    db.batch(statements).await?;Ok(())
}

// Transport errors are mapped to the original upstream status/retryable shape.
// No API key or provider body is logged, redirected or returned.
pub(super) async fn fetch_once(key:&str,body:&str,monitor:bool)->std::result::Result<(u16,Value),u16>{
    fetch_endpoint(key,body,if monitor{FareEndpoint::OneWay}else{FareEndpoint::Search}).await
}
pub(crate) enum FareEndpoint { Search, OneWay, RoundTrip }
pub(crate) async fn fetch_endpoint(key:&str,body:&str,endpoint:FareEndpoint)->std::result::Result<(u16,Value),u16>{
    fn make_request(key:&str,body:&str,endpoint:FareEndpoint)->Result<Request>{
        let headers=Headers::new();headers.set("content-type","application/json")?;headers.set("accept","application/json")?;headers.set("x-api-key",key)?;
        let mut init=RequestInit::new();init.with_method(Method::Post).with_headers(headers).with_redirect(RequestRedirect::Error).with_body(Some(s(body)));
        let url=match endpoint{
            FareEndpoint::OneWay=>"https://ignav.com/api/fares/one-way",
            FareEndpoint::RoundTrip=>"https://ignav.com/api/fares/round-trip",
            FareEndpoint::Search=>"https://ignav.com/api/fares/search",
        };
        Request::new_with_init(url,&init)
    }
    let request=make_request(key,body,endpoint).map_err(|_|0u16)?;
    let controller=AbortController::default();let signal=controller.signal();
    let work=Box::pin(async{
        let mut response=Fetch::Request(request).send_with_signal(&signal).await.map_err(|_|0u16)?;
        let status=response.status_code();
        if !(200..300).contains(&status){return Ok((status,Value::Null));}
        // Status success is recorded even when the returned JSON is malformed.
        if response.headers().get("content-length").ok().flatten().and_then(|v|v.parse::<usize>().ok()).is_some_and(|n|n>8_388_608){return Ok((status,Value::Null));}
        let bytes=response.bytes().await.map_err(|_|0u16)?;
        let payload=if bytes.len()>8_388_608{Value::Null}else{serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null)};
        Ok((status,payload))
    });
    let timer=Box::pin(Delay::from(Duration::from_secs(20)));
    let outcome=match select(work,timer).await{Either::Left((result,_))=>result,Either::Right((_,pending))=>{controller.abort();drop(pending);Err(0u16)}};
    outcome
}
async fn fetch_ignav(db:&D1Database,search:&Search,key:&str,lease:&mut String)->std::result::Result<Value,u16>{
    for attempt in 0..3u64{
        // Renew the legacy 35 s lease before every 20 s provider attempt;
        // a previous owner's finally block cannot delete this lease.
        if !renew(db,&search.key,lease).await.unwrap_or(false){return Err(0);}
        let status=match fetch_once(key,&search.identity,false).await{
            Ok((status,value)) if (200..300).contains(&status)=>return Ok(value),
            Ok((status,_))=>status,Err(status)=>status,
        };
        if !matches!(status,0|424|503)||attempt==2{return Err(status);}
        Delay::from(Duration::from_millis(350*(attempt+1))).await;
    }
    Err(0)
}
async fn run_locked(db:&D1Database,search:&Search,key:&str,fixture:Option<&Value>,lease:&mut String)->Result<Response>{
    // Close the read/acquire race: the previous owner may have filled D1.
    if let Some(hit)=cached(db,search).await?{return Response::from_json(&hit);}
    let observed=iso(js_sys::Date::now())?;
    let result=if let Some(fixture)=fixture{Ok(fixture["response"].clone())}else{fetch_ignav(db,search,key,lease).await};
    let upstream=match result{Ok(value)=>value,Err(status)=>return upstream_error(status)};
    // As in the source, only successful provider responses count. The fixture
    // uses an isolated synthetic D1 ledger; no actual paid request takes place.
    let _=usage(db,&observed).await;
    let Some(payload)=ignav::response(&search.body,&upstream,&observed,js_sys::Date::now() as i64)else{return upstream_error(0)};
    // Preserve the original best-effort cache write: valid observed fares can
    // still be returned if storage temporarily fails.
    let _=store(db,search,&payload,&observed).await;
    Response::from_json(&payload)
}
pub async fn dispatch(mut req:Request,env:&Env)->Result<Response>{
    if req.method().to_string()!="POST"{let mut r=error(405,"METHOD_NOT_ALLOWED")?;r.headers_mut().set("allow","POST")?;return Ok(r);}
    let fixtures=!crate::client_runtime::live(env)&&!PRODUCTION_READY&&env.var("KEPLER_FLIGHT_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()==Some("local-fixtures-v1");
    let live=crate::client_runtime::live(env);
    let key=if live{env.secret("IGNAV_API_KEY").ok().map(|v|v.to_string().trim().to_owned()).unwrap_or_default()}else{String::new()};
    if !fixtures&&key.is_empty(){return error(503,"FLIGHT_PROVIDER_NOT_CONFIGURED");}
    if req.headers().get("content-length")?.and_then(|v|v.parse::<usize>().ok()).is_some_and(|n|n>16384){return error(413,"REQUEST_TOO_LARGE");}
    let bytes=req.bytes().await?;if bytes.len()>16384{return error(413,"REQUEST_TOO_LARGE");}
    let Ok(body)=serde_json::from_slice::<Value>(&bytes)else{return error(400,"INVALID_JSON")};
    let search=match Search::parse(&body,js_sys::Date::now() as i64){Ok(v)=>v,Err(code)=>return error(400,code)};
    let db=env.d1("HOTELS_DB")?;
    if let Some(hit)=cached(&db,&search).await?{return Response::from_json(&hit);}
    let fixture=if fixtures{env.var("KEPLER_IGNAV_FIXTURE_PAYLOAD").ok().and_then(|v|serde_json::from_str::<Value>(&v.to_string()).ok()).filter(|f|f["request"]==search.body&&f.get("response").is_some())}else{None};
    if key.is_empty()&&fixture.is_none(){return error(503,"FLIGHT_PROVIDER_NOT_CONFIGURED");}
    let mut lease=acquire(&db,&search.key).await?;
    if lease.is_none(){
        for _ in 0..8{
            Delay::from(Duration::from_millis(250)).await;
            if let Some(hit)=cached(&db,&search).await?{return Response::from_json(&hit);}
        }
        lease=acquire(&db,&search.key).await?;
    }
    // The original fallback could buy a second paid request after two seconds
    // despite another live owner. Fail closed with the existing retryable error
    // instead. This deliberate safety difference is recorded in the report.
    let Some(mut lease)=lease else{return upstream_error(0)};
    let result=run_locked(&db,&search,&key,fixture.as_ref(),&mut lease).await;
    // Release only the exact owned expiry, never a newer worker's lock.
    let release=db.prepare(RELEASE).bind(&[s(&search.key),s(&lease)]);
    if let Ok(statement)=release{let _=statement.run().await;}
    result
}
