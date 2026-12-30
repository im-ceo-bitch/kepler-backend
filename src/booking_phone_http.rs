//! Booking-bound phone verification from client-account-security.ts.
//! Booking proofs cannot change an established login identity in the preview.
use crate::{registration_http as reg, PRODUCTION_READY};
use kepler_identity::{contact::{challenge_id,challenge_salt,clean,normalize_phone,valid_uzbek_phone},otp_digest,random_otp,random_token,secret_eq,sha256_hex,MAX_PASSWORD_ITERATIONS};
use serde::Deserialize;
use serde_json::{json,Value};
use wasm_bindgen::JsValue;
use worker::{Env,Request,Response,Result};

pub const STATUS: &str = "SELECT phone_normalized,verified_at FROM iumrah_client_account_phones WHERE pilgrim_id=?1 LIMIT 1";
pub const UNESTABLISHED: &str = "SELECT p.id FROM pilgrims p WHERE p.id=?1 AND EXISTS(SELECT 1 FROM pilgrim_trips WHERE booking_id=?2 AND pilgrim_id=p.id) AND NOT EXISTS(SELECT 1 FROM iumrah_accounts WHERE pilgrim_id=p.id) AND NOT EXISTS(SELECT 1 FROM iumrah_client_account_emails WHERE pilgrim_id=p.id AND verified_at IS NOT NULL) AND NOT EXISTS(SELECT 1 FROM iumrah_client_apple_links WHERE pilgrim_id=p.id) AND NOT EXISTS(SELECT 1 FROM iumrah_client_google_links WHERE pilgrim_id=p.id) AND NOT EXISTS(SELECT 1 FROM iumrah_client_devices WHERE pilgrim_id=p.id AND revoked_at IS NULL) AND NOT EXISTS(SELECT 1 FROM iumrah_account_sessions WHERE pilgrim_id=p.id AND revoked_at IS NULL)";
pub const CONFIRM_GUARD: &str = "INSERT INTO iumrah_client_security_audit(id,pilgrim_id,event_type,created_at) SELECT ?1,p.id,'booking_phone_verified',?2 FROM pilgrims p WHERE p.id=?3 AND EXISTS(SELECT 1 FROM pilgrim_trips WHERE booking_id=?4 AND pilgrim_id=p.id) AND NOT EXISTS(SELECT 1 FROM iumrah_accounts WHERE pilgrim_id=p.id) AND NOT EXISTS(SELECT 1 FROM iumrah_client_account_emails WHERE pilgrim_id=p.id AND verified_at IS NOT NULL) AND NOT EXISTS(SELECT 1 FROM iumrah_client_apple_links WHERE pilgrim_id=p.id) AND NOT EXISTS(SELECT 1 FROM iumrah_client_google_links WHERE pilgrim_id=p.id) AND NOT EXISTS(SELECT 1 FROM iumrah_client_devices WHERE pilgrim_id=p.id AND revoked_at IS NULL) AND NOT EXISTS(SELECT 1 FROM iumrah_account_sessions WHERE pilgrim_id=p.id AND revoked_at IS NULL) AND EXISTS(SELECT 1 FROM iumrah_client_sms_challenges WHERE id=?5 AND id LIKE 'sms-booking-%' AND purpose='verify_phone' AND pilgrim_id=p.id AND phone_normalized=?6 AND phone_display=?7 AND code_hash=?8 AND code_salt=?9 AND code_iterations=?10 AND consumed_at IS NULL AND expires_at>?2 AND attempts<max_attempts) AND NOT EXISTS(SELECT 1 FROM iumrah_client_account_phones WHERE phone_normalized=?6 AND pilgrim_id<>p.id) AND NOT EXISTS(SELECT 1 FROM iumrah_client_account_phones WHERE pilgrim_id=p.id AND verified_at IS NOT NULL AND phone_normalized<>?6) RETURNING id";
pub const CONSUME_VERIFIED: &str = "UPDATE iumrah_client_sms_challenges SET consumed_at=?1,provider_status=COALESCE(provider_status,'verified') WHERE id=?2 AND pilgrim_id=?3 AND consumed_at IS NULL AND EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?4 AND pilgrim_id=?3)";
#[derive(Deserialize)] struct Challenge {id:String,pilgrim_id:Option<u64>,normalized:String,display:String,code_salt:String,code_hash:String,code_iterations:u32}
fn s(v:&str)->JsValue{JsValue::from_str(v)}
fn n(v:u64)->JsValue{JsValue::from_f64(v as f64)}
fn entropy()->worker::Error{worker::Error::RustError("entropy unavailable".into())}
fn iso(ms:f64)->Result<String>{js_sys::Date::new(&JsValue::from_f64(ms)).to_iso_string().as_string().ok_or_else(||worker::Error::RustError("clock unavailable".into()))}
fn err(status:u16,error:&str)->Result<Response>{Ok(Response::from_json(&json!({"ok":false,"error":error}))?.with_status(status))}
fn text(v:&Value,key:&str,max:usize)->String{clean(v[key].as_str().unwrap_or(""),max)}
pub fn is_path(path:&str)->bool{matches!(path,"/api/package/client/account/phone/status"|"/api/package/client/account/phone/start"|"/api/package/client/account/phone/confirm")}
pub async fn dispatch(mut req:Request,env:&Env)->Result<Response>{
 let path=req.path();let status=path.ends_with("/status");let start=path.ends_with("/start");let expected=if status{"GET"}else{"POST"};
 if req.method().to_string()!=expected{let mut r=err(405,"METHOD_NOT_ALLOWED")?;r.headers_mut().set("allow",expected)?;return Ok(r);}
 let fixtures=env.var("KEPLER_IDENTITY_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()==Some("local-fixtures-v1");
 let live=(PRODUCTION_READY||crate::client_runtime::live(env))&&env.var("KEPLER_IDENTITY_PROVIDER_MODE").ok().map(|v|v.to_string()).as_deref()==Some("live-v1");
 if !fixtures&&!live{return err(503,"IDENTITY_PREVIEW_DISABLED");}
 let body=if status{Value::Null}else{if req.headers().get("content-length")?.and_then(|v|v.parse::<usize>().ok()).is_some_and(|v|v>16384){return err(413,"REQUEST_TOO_LARGE");}let bytes=req.bytes().await?;if bytes.len()>16384{return err(413,"REQUEST_TOO_LARGE");}serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null)};
 let booking=if status{clean(&req.url()?.query_pairs().find(|(k,_)|k=="bookingID").map(|(_,v)|v.into_owned()).unwrap_or_default(),80)}else{text(&body,"bookingID",80)};
 let db=env.d1("HOTELS_DB")?;let pid=match reg::booking_owner(&req,env,&db,&booking).await?{Ok(id)=>id,Err((code,message))=>return err(code,message)};
 if status{let row=db.prepare(STATUS).bind(&[n(pid)])?.first::<Value>(None).await?.unwrap_or(Value::Null);let verified=clean(row["verified_at"].as_str().unwrap_or(""),80);return Response::from_json(&json!({"ok":true,"verified":!verified.is_empty(),"phone":clean(row["phone_normalized"].as_str().unwrap_or(""),40),"verifiedAt":verified}));}
 if db.prepare(UNESTABLISHED).bind(&[n(pid),s(&booking)])?.first::<Value>(None).await?.is_none(){return err(409,"ACCOUNT_ALREADY_ACTIVE");}
 let ms=js_sys::Date::now();let now=iso(ms)?;
 if start{
  let phone=normalize_phone(body["phone"].as_str().unwrap_or(""));if !phone.starts_with("+998"){return err(400,"SMS_COUNTRY_UNSUPPORTED");}if !valid_uzbek_phone(&phone){return err(400,"PHONE_INVALID");}
  if db.prepare(reg::SMS_COLLISION).bind(&[s(&phone),n(pid)])?.first::<Value>(None).await?.is_some(){return err(409,"PHONE_ALREADY_CONNECTED");}
  let existing=db.prepare(STATUS).bind(&[n(pid)])?.first::<Value>(None).await?.unwrap_or(Value::Null);
  if existing["verified_at"].as_str().is_some_and(|v|!v.is_empty())&&existing["phone_normalized"].as_str()!=Some(phone.as_str()){return err(409,"ACCOUNT_ALREADY_ACTIVE");}
  if !live||!crate::contact_delivery::configured(env,true){return err(503,"SMS_DELIVERY_NOT_CONFIGURED");}
  let raw=challenge_id(true).ok_or_else(entropy)?;let id=format!("sms-booking-{}",raw.trim_start_matches("sms-"));let code=random_otp().ok_or_else(entropy)?;let salt=challenge_salt().ok_or_else(entropy)?;let hash=otp_digest(&code,&salt,MAX_PASSWORD_ITERATIONS).ok_or_else(entropy)?;
  let expires=iso(ms+600_000.0)?;let since=iso(ms-3_600_000.0)?;let ip=clean(&req.headers().get("cf-connecting-ip")?.unwrap_or_default(),80);let ip_hash=if ip.is_empty(){String::new()}else{sha256_hex(&ip)};
  if db.prepare(reg::SMS_CREATE).bind(&[s(&id),s("verify_phone"),n(pid),s(&phone),s(&phone),s(&salt),s(&hash),s(&expires),s(&now),s(&ip_hash),s(&since)])?.first::<Value>(None).await?.is_none(){return err(429,"SMS_RATE_LIMITED");}
  let delivered=match crate::contact_delivery::sms(env,&phone,&code).await{Ok(Some(d))=>db.prepare(reg::SMS_DELIVERED).bind(&[d.sms_id.as_deref().map(s).unwrap_or(JsValue::NULL),d.request_id.as_deref().map(s).unwrap_or(JsValue::NULL),s(&d.status),s(&id)])?.run().await.is_ok(),_=>false};
  if !delivered{db.prepare(reg::SMS_CANCEL).bind(&[s(&iso(js_sys::Date::now())?),s(&id)])?.run().await?;return err(503,"SMS_DELIVERY_UNAVAILABLE");}
  let audit=format!("audit-{}",random_token().ok_or_else(entropy)?);db.prepare(reg::BOOKING_SMS_AUDIT).bind(&[s(&audit),n(pid),s("booking_phone_verification_started"),s(&now)])?.run().await?;
  return Response::from_json(&json!({"ok":true,"challengeID":id,"expiresAt":expires,"phone":phone}));
 }
 let id=text(&body,"challengeID",120);let code=text(&body,"code",12);
 if !id.starts_with("sms-booking-")||code.len()!=6||!code.bytes().all(|b|b.is_ascii_digit()){return err(400,"VERIFICATION_CODE_INVALID");}
 let Some(c)=db.prepare(reg::SMS_READ).bind(&[s(&id),s("verify_phone"),s(&now)])?.first::<Challenge>(None).await?else{return err(400,"VERIFICATION_CODE_INVALID")};
 if c.pilgrim_id!=Some(pid){return err(400,"VERIFICATION_CODE_INVALID");}
 let Some(hash)=otp_digest(&code,&c.code_salt,c.code_iterations)else{return err(400,"VERIFICATION_CODE_INVALID")};
 if !secret_eq(&hash,&c.code_hash){db.prepare(reg::SMS_BAD).bind(&[s(&id),s("verify_phone"),s(&iso(js_sys::Date::now())?),s(&c.code_hash)])?.run().await?;return err(400,"VERIFICATION_CODE_INVALID");}
 if db.prepare(reg::SMS_COLLISION).bind(&[s(&c.normalized),n(pid)])?.first::<Value>(None).await?.is_some(){return err(409,"PHONE_ALREADY_CONNECTED");}
 let now=iso(js_sys::Date::now())?;let audit=format!("audit-{}",random_token().ok_or_else(entropy)?);
 let results=db.batch(vec![db.prepare(CONFIRM_GUARD).bind(&[s(&audit),s(&now),n(pid),s(&booking),s(&c.id),s(&c.normalized),s(&c.display),s(&c.code_hash),s(&c.code_salt),n(c.code_iterations as u64)])?,db.prepare(reg::SMS_LINK).bind(&[n(pid),s(&c.normalized),s(&c.display),s(&now),s(&audit)])?,db.prepare(reg::SMS_PROFILE).bind(&[n(pid),s(&c.display),s(&now),s(&audit)])?,db.prepare(CONSUME_VERIFIED).bind(&[s(&now),s(&c.id),n(pid),s(&audit)])?,db.prepare(reg::SMS_CONSUME).bind(&[s(&now),s(&c.id),n(pid),s(&audit)])?]).await?;
 if results.first().ok_or_else(||worker::Error::RustError("missing verification result".into()))?.results::<Value>()?.len()!=1{return err(400,"VERIFICATION_CODE_INVALID");}
 Response::from_json(&json!({"ok":true,"phone":c.normalized,"verifiedAt":now}))
}
