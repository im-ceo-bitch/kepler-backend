//! Legacy HotelsWorker account activation and booking attachment. Unlike the
//! device-bound package API, the original legacy surface issues an unbound
//! 90-day account session. Existing session and D1 infrastructure are reused.
use crate::{booking_identity as booking,storage::Storage};
use kepler_identity::{bearer,legacy_password_digest,random_token,sha256_hex,Pilgrim,MAX_PASSWORD_ITERATIONS};
use serde_json::{json,Value};
use wasm_bindgen::JsValue;
use worker::{Env,Request,Response,Result};

pub const ACTIVATE_ACCOUNT: &str = "INSERT INTO iumrah_accounts(pilgrim_id,password_salt,password_hash,password_iterations,activated_at,password_updated_at) SELECT ?1,?2,?3,?4,?5,?5 WHERE EXISTS(SELECT 1 FROM pilgrim_trips WHERE booking_id=?6 AND pilgrim_id=?1 AND status IN ('availability_check','payment_pending')) ON CONFLICT(pilgrim_id) DO UPDATE SET password_salt=excluded.password_salt,password_hash=excluded.password_hash,password_iterations=excluded.password_iterations,password_updated_at=excluded.password_updated_at,failed_attempts=0,locked_until=NULL,last_login_at=NULL WHERE (iumrah_accounts.password_iterations<=0 OR iumrah_accounts.password_iterations>?4) RETURNING pilgrim_id";
pub const ACTIVATE_SESSION: &str = "INSERT INTO iumrah_account_sessions(token_hash,pilgrim_id,created_at,expires_at,last_used_at) SELECT ?1,a.pilgrim_id,?2,?3,?2 FROM iumrah_accounts a WHERE a.pilgrim_id=?4 AND a.password_hash=?5 AND a.password_salt=?6 AND a.password_iterations=?7 AND EXISTS(SELECT 1 FROM pilgrim_trips WHERE booking_id=?8 AND pilgrim_id=a.pilgrim_id AND status IN ('availability_check','payment_pending'))";
fn s(v:&str)->JsValue{JsValue::from_str(v)}
fn n(v:u64)->JsValue{JsValue::from_f64(v as f64)}
fn iso(ms:f64)->Result<String>{js_sys::Date::new(&JsValue::from_f64(ms)).to_iso_string().as_string().ok_or_else(||worker::Error::RustError("clock unavailable".into()))}
fn error(status:u16,code:&str)->Result<Response>{Ok(Response::from_json(&json!({"ok":false,"error":code}))?.with_status(status))}
fn clean_id(value:&Value,max:usize)->String{if value.is_null(){return String::new();}kepler_identity::contact::clean(&kepler_identity::legacy_hotel::js_string(value).replace('\0',""),max)}

pub fn is_path(path:&str)->bool{matches!(path,"/api/catalog/hotels/client/account/activate"|"/api/catalog/hotels/client/account/link-booking")}
pub async fn dispatch(mut req:Request,env:&Env)->Result<Response>{
    if req.method().to_string()!="POST"{let mut r=error(405,"METHOD_NOT_ALLOWED")?;r.headers_mut().set("allow","POST")?;return Ok(r);}
    if crate::PRODUCTION_READY||env.var("KEPLER_IDENTITY_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()!=Some("local-fixtures-v1"){return error(503,"IDENTITY_PREVIEW_DISABLED");}
    let link=req.path().ends_with("/link-booking");let storage=Storage::new(env);let hotels=storage.hotels()?;
    let now=iso(js_sys::Date::now())?;
    // Legacy link authenticates the account before reading the booking body.
    let actor=if link{
        let header=req.headers().get("authorization")?.unwrap_or_default();
        let Some(token)=bearer(&header)else{return error(401,"ACCOUNT_AUTH_REQUIRED")};
        let Some(p)=storage.account(&sha256_hex(token),&now).await?else{return error(401,"ACCOUNT_SESSION_EXPIRED")};
        Some(p.id)
    }else{None};
    if req.headers().get("content-length")?.and_then(|v|v.parse::<usize>().ok()).is_some_and(|n|n>16384){return error(413,"REQUEST_TOO_LARGE");}
    let bytes=req.bytes().await?;if bytes.len()>16384{return error(413,"REQUEST_TOO_LARGE");}
    let body=serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
    let id=clean_id(&body["bookingID"],180);let password=kepler_identity::legacy_hotel::js_string(&body["password"]);
    if link&&id.is_empty(){return error(400,"BOOKING_ID_REQUIRED");}
    if !link&&(id.is_empty()||!(8..=128).contains(&password.encode_utf16().count())){return error(400,"INVALID_ACCOUNT_DATA");}
    let token=clean_id(&json!(req.headers().get("x-booking-token")?.unwrap_or_default()),1024);
    if token.is_empty(){return error(401,"UNAUTHORIZED");}
    let bookings=match storage.bookings(){Ok(v)=>v,Err(_)=>return error(403,"BOOKING_ACCESS_DENIED")};
    let authorized=match booking::authorize_booking(&bookings,&id,&token).await{Ok(Some(v))=>v,Ok(None)=>return error(404,"BOOKING_NOT_FOUND"),Err(_)=>return error(403,"BOOKING_ACCESS_DENIED")};
    if let Some(pid)=actor{return match booking::link_booking(&bookings,&hotels,&authorized,pid).await?{Ok(v)=>Response::from_json(&v),Err((status,code))=>error(status,code)}}
    let trip=match booking::sync_booking_trip(&bookings,&hotels,&authorized).await{Ok(Some(v))=>v,Ok(None)=>return error(410,"BOOKING_DELETED"),Err(_)=>return error(503,"BOOKING_SYNC_FAILED")};
    if !matches!(booking::normalized_trip_status(trip["status"].as_str().unwrap_or("")),"availability_check"|"payment_pending"){return error(409,"ACCOUNT_ACTIVATION_NOT_AVAILABLE");}
    let Some(pid)=trip["pilgrim_id"].as_u64()else{return error(503,"BOOKING_SYNC_FAILED")};
    if hotels.prepare("SELECT pilgrim_id FROM iumrah_accounts WHERE pilgrim_id=?1 AND password_iterations>0 AND password_iterations<=?2").bind(&[n(pid),n(u64::from(MAX_PASSWORD_ITERATIONS))])?.first::<Value>(None).await?.is_some(){return error(409,"ACCOUNT_ALREADY_ACTIVE");}
    let salt=kepler_identity::contact::challenge_salt().ok_or_else(||worker::Error::RustError("entropy unavailable".into()))?;
    let Some(hash)=legacy_password_digest(&password,&salt,MAX_PASSWORD_ITERATIONS)else{return error(503,"PASSWORD_SETUP_UNAVAILABLE")};
    let session=random_token().ok_or_else(||worker::Error::RustError("entropy unavailable".into()))?;
    let session_hash=sha256_hex(&session);let ms=js_sys::Date::now();let now=iso(ms)?;let expires=iso(ms+90.0*86_400_000.0)?;
    let iterations=n(u64::from(MAX_PASSWORD_ITERATIONS));
    // Same password and session data as the original. Recheck eligibility and
    // make both writes atomic to avoid a concurrent second activation.
    let result=hotels.batch(vec![
        hotels.prepare(ACTIVATE_ACCOUNT).bind(&[n(pid),s(&salt),s(&hash),iterations.clone(),s(&now),s(&id)])?,
        hotels.prepare(ACTIVATE_SESSION).bind(&[s(&session_hash),s(&now),s(&expires),n(pid),s(&hash),s(&salt),iterations,s(&id)])?,
        hotels.prepare(crate::storage::PROFILE).bind(&[s(&session_hash),s(&now)])?,
    ]).await?;
    let Some(p)=result.last().ok_or_else(||worker::Error::RustError("missing activation result".into()))?.results::<Pilgrim>()?.into_iter().next()else{return error(409,"ACCOUNT_ALREADY_ACTIVE")};
    Response::from_json(&json!({"ok":true,"account":p.profile(true),"session":{"token":session,"expiresAt":expires}}))
}
