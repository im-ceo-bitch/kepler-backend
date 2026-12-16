//! Legacy HotelsWorker account surface. Shares the canonical credential store
//! and session validation; the old password-only login is intentionally kept
//! distinct from the device-bound package login. Preview fixtures only.
use crate::{login, storage::Storage};
use kepler_identity::{bearer, legacy_password_digest, random_token, secret_eq, sha256_hex, Pilgrim, MAX_PASSWORD_ITERATIONS};
use kepler_identity::legacy_hotel::{decode_id, profile_input, js_string};
use serde::Deserialize;
use serde_json::{json, Value};
use wasm_bindgen::JsValue;
use worker::{Env, Request, Response, Result};

pub const LEGACY_ISSUE: &str = "INSERT INTO iumrah_account_sessions(token_hash,pilgrim_id,created_at,expires_at,last_used_at) SELECT ?1,a.pilgrim_id,?2,?3,?2 FROM iumrah_accounts a JOIN pilgrims p ON p.id=a.pilgrim_id WHERE a.pilgrim_id=?4 AND a.password_hash=?5 AND a.password_salt=?6 AND a.password_iterations=?7 AND (a.locked_until IS NULL OR a.locked_until<=?2)";
pub const LEGACY_SUCCESS: &str = "UPDATE iumrah_accounts SET failed_attempts=0,locked_until=NULL,last_login_at=?1 WHERE pilgrim_id=?2 AND EXISTS(SELECT 1 FROM iumrah_account_sessions WHERE token_hash=?3 AND pilgrim_id=?2)";
pub const LEGACY_PROFILE: &str = "UPDATE pilgrims SET first_name=?1,last_name=?2,display_name=?3,phone=?4,email=?5,telegram=?6,whatsapp=?7,updated_at=?8 WHERE id=?9 AND EXISTS(SELECT 1 FROM iumrah_account_sessions WHERE pilgrim_id=?9 AND token_hash=?10 AND revoked_at IS NULL AND expires_at>?8) RETURNING id,first_name,last_name,display_name,phone,email,telegram,whatsapp";
#[derive(Deserialize)]
struct Credential { password_salt:String, password_hash:String, password_iterations:u32, locked_until:Option<String> }
#[derive(Deserialize)]
struct Lock { locked_until:Option<String> }
fn s(value:&str)->JsValue { JsValue::from_str(value) }
fn n(value:u64)->JsValue { JsValue::from_f64(value as f64) }
fn iso(ms:f64)->Result<String> { js_sys::Date::new(&JsValue::from_f64(ms)).to_iso_string().as_string().ok_or_else(||worker::Error::RustError("clock unavailable".into())) }
fn error(status:u16,code:&str)->Result<Response> { Ok(Response::from_json(&json!({"ok":false,"error":code}))?.with_status(status)) }
pub fn handles(path:&str, method:&str)->bool {
    path=="/api/catalog/hotels/client/account/login" || (path=="/api/catalog/hotels/client/account/profile" && method=="PUT")
}
pub async fn dispatch(mut req:Request,env:&Env)->Result<Response> {
    let path=req.path();
    let is_login=path.ends_with("/login");
    let expected=if is_login {"POST"} else {"PUT"};
    if req.method().to_string()!=expected { let mut response=error(405,"METHOD_NOT_ALLOWED")?;response.headers_mut().set("allow",expected)?;return Ok(response); }
    if crate::PRODUCTION_READY || env.var("KEPLER_IDENTITY_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()!=Some("local-fixtures-v1") {return error(503,"IDENTITY_PREVIEW_DISABLED");}
    let ms=js_sys::Date::now(); let now=iso(ms)?;
    let storage=Storage::new(env);
    // Original profile endpoint authenticates before processing its body.
    let actor=if is_login {None} else {
        let header=req.headers().get("authorization")?.unwrap_or_default();
        let Some(token)=bearer(&header) else {return error(401,"ACCOUNT_AUTH_REQUIRED")};
        let hash=sha256_hex(token);
        let Some(p)=storage.account(&hash,&now).await? else {return error(401,"ACCOUNT_SESSION_EXPIRED")};
        Some((hash,p.id))
    };
    if req.headers().get("content-length")?.and_then(|v|v.parse::<usize>().ok()).is_some_and(|n|n>16384){return error(413,"REQUEST_TOO_LARGE");}
    let bytes=req.bytes().await?; if bytes.len()>16384 {return error(413,"REQUEST_TOO_LARGE");}
    let body=serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
    let db=storage.hotels()?;
    if let Some((hash,id))=actor {
        let fields=match profile_input(&body){Ok(v)=>v,Err(code)=>return error(400,code)};
        let now=iso(js_sys::Date::now())?;
        let row=db.prepare(LEGACY_PROFILE).bind(&[s(&fields.first_name),s(&fields.last_name),s(&fields.display_name),s(&fields.phone),s(&fields.email),s(&fields.telegram),s(&fields.whatsapp),s(&now),n(id),s(&hash)])?.first::<Pilgrim>(None).await?;
        let Some(p)=row else{return error(401,"ACCOUNT_SESSION_EXPIRED")};
        return Response::from_json(&json!({"ok":true,"account":p.profile(true)}));
    }
    let id=decode_id(&body);
    let password=js_string(&body["password"]);
    if id==0 || !(8..=128).contains(&password.encode_utf16().count()) {return error(401,"INVALID_CREDENTIALS");}
    let pid=n(id);
    let Some(c)=db.prepare(login::CREDENTIAL).bind(&[pid.clone()])?.first::<Credential>(None).await? else{return error(401,"INVALID_CREDENTIALS")};
    if c.password_iterations==0 || c.password_iterations>MAX_PASSWORD_ITERATIONS {return error(409,"ACCOUNT_PASSWORD_RESET_REQUIRED");}
    if c.locked_until.as_deref().is_some_and(|v|v>now.as_str()){return error(423,"ACCOUNT_TEMPORARILY_LOCKED");}
    let Some(expected)=legacy_password_digest(&password,&c.password_salt,c.password_iterations) else{return error(503,"PASSWORD_LOGIN_UNAVAILABLE")};
    let iterations=n(u64::from(c.password_iterations));
    if !secret_eq(&expected,&c.password_hash) {
        let lock=iso(ms+900_000.0)?;
        let result=db.prepare(login::FAILED).bind(&[s(&lock),pid,s(&c.password_hash),s(&c.password_salt),iterations,s(&now)])?.first::<Lock>(None).await?;
        return if result.and_then(|r|r.locked_until).is_some(){error(423,"ACCOUNT_TEMPORARILY_LOCKED")}else{error(401,"INVALID_CREDENTIALS")};
    }
    let token=random_token().ok_or_else(||worker::Error::RustError("entropy unavailable".into()))?;
    let hash=sha256_hex(&token); let ms=js_sys::Date::now(); let now=iso(ms)?; let expires=iso(ms+90.0*86_400_000.0)?;
    // Match the old unbound session format, but recheck the verified password
    // version in the same transaction so a concurrent reset cannot issue it.
    let result=db.batch(vec![
        db.prepare(LEGACY_ISSUE).bind(&[s(&hash),s(&now),s(&expires),pid.clone(),s(&c.password_hash),s(&c.password_salt),iterations])?,
        db.prepare(LEGACY_SUCCESS).bind(&[s(&now),pid,s(&hash)])?,
        db.prepare(crate::storage::PROFILE).bind(&[s(&hash),s(&now)])?,
    ]).await?;
    let Some(p)=result.last().ok_or_else(||worker::Error::RustError("missing login result".into()))?.results::<Pilgrim>()?.into_iter().next() else{return error(401,"INVALID_CREDENTIALS")};
    Response::from_json(&json!({"ok":true,"account":p.profile(true),"session":{"token":token,"expiresAt":expires}}))
}
