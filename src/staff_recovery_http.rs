//! Port of core/lib/staff-recovery.js; owner-only, isolated preview.
use kepler_identity::{random_otp, random_staff_hex, recovered_staff_password_digest, secret_eq, staff_recovery_digest};
use serde::Deserialize;
use serde_json::{json, Value};
use wasm_bindgen::JsValue;
use worker::{Env, Fetch, Headers, Method, Request, RequestInit, RequestRedirect, Response, Result};

pub const INIT: &str = "INSERT INTO staff_recovery_state(id) VALUES(1) ON CONFLICT(id) DO NOTHING";
pub const ISSUE: &str = "UPDATE staff_recovery_state SET challenge_id=?,code_hash=?,expires_at=?,attempts=0,sent_at=?,window_start=CASE WHEN window_start<=? THEN ? ELSE window_start END,window_count=CASE WHEN window_start<=? THEN 1 ELSE window_count+1 END WHERE id=1 AND sent_at<=? AND (window_start<=? OR window_count<5) RETURNING id";
pub const CLEAR: &str = "UPDATE staff_recovery_state SET code_hash=NULL,expires_at=0 WHERE id=1 AND challenge_id=?";
pub const READ: &str = "SELECT challenge_id,code_hash,expires_at,attempts FROM staff_recovery_state WHERE id=1";
pub const ATTEMPT: &str = "UPDATE staff_recovery_state SET attempts=attempts+1 WHERE id=1 AND challenge_id=? AND code_hash IS NOT NULL AND expires_at>? AND attempts<5";
pub const FINISH: &str = "UPDATE staff_recovery_state SET password_salt=?,password_hash=?,credential_version=credential_version+1,challenge_id=NULL,code_hash=NULL,expires_at=0,attempts=0 WHERE id=1 AND challenge_id=? AND code_hash=? AND expires_at>? AND attempts<5 RETURNING id";
#[derive(Deserialize)]
struct State { challenge_id: Option<String>, code_hash: Option<String>, expires_at: i64, attempts: i64 }
fn s(v:&str)->JsValue{JsValue::from_str(v)}
fn n(v:i64)->JsValue{JsValue::from_f64(v as f64)}
fn now()->i64{js_sys::Date::now() as i64}
fn raw(env:&Env,name:&str)->String{env.secret(name).ok().map(|v|v.to_string()).or_else(||env.var(name).ok().map(|v|v.to_string())).unwrap_or_default()}
fn address(v:&str)->String{v.trim().to_lowercase()}
fn valid_email(v:&str)->bool{
    if v.encode_utf16().count()>254 || v.chars().any(|c|c.is_whitespace()||matches!(c,','|'<'|'>')) {return false;}
    let Some((local,domain))=v.split_once('@') else{return false};
    let Some((host,tld))=domain.rsplit_once('.') else{return false};
    !local.is_empty()&&!host.is_empty()&&!tld.is_empty()&&!domain.contains('@')
}
fn fail(error:&str,status:u16)->Result<Response>{Ok(Response::from_json(&json!({"ok":false,"error":error}))?.with_status(status))}
fn entropy()->worker::Error{worker::Error::RustError("staff recovery cryptography unavailable".into())}
fn hex(v:&str,len:usize)->bool{v.len()==len&&v.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))}
pub fn is_path(p:&str)->bool{matches!(p,"/api/auth/staff/recovery/start"|"/api/auth/staff/recovery/confirm")}
async fn deliver(key:&str,sender:&str,owner:&str,challenge:&str,code:&str)->std::result::Result<(),&'static str>{
    let headers=Headers::new();
        headers.set("authorization",&format!("Bearer {key}")).map_err(|_|"STAFF_RECOVERY_EMAIL_FAILED")?;
        headers.set("content-type","application/json").map_err(|_|"STAFF_RECOVERY_EMAIL_FAILED")?;
        headers.set("idempotency-key",&format!("staff-recovery-{challenge}")).map_err(|_|"STAFF_RECOVERY_EMAIL_FAILED")?;
        let body=json!({"from":format!("iumrah Business <{sender}>"),"to":[owner],"subject":"iumrah Business — код восстановления","text":format!("Код восстановления: {code}\nДействует 10 минут. Никому не сообщайте код. Если вы не запрашивали его, проигнорируйте письмо.")});
        let mut init=RequestInit::new();init.with_method(Method::Post).with_headers(headers).with_redirect(RequestRedirect::Error).with_body(Some(s(&body.to_string())));
        let req=Request::new_with_init("https://api.resend.com/emails",&init).map_err(|_|"STAFF_RECOVERY_EMAIL_FAILED")?;
    let controller=worker::AbortController::default();let signal=controller.signal();
    let fetch=Fetch::Request(req);
    let task=Box::pin(async {
        let mut result=fetch.send_with_signal(&signal).await.map_err(|_|"STAFF_RECOVERY_EMAIL_FAILED")?;
        match result.status_code(){200..=299=>{},401|403=>return Err("STAFF_RECOVERY_MAIL_AUTH"),429=>return Err("STAFF_RECOVERY_MAIL_RATE_LIMIT"),400..=499=>return Err("STAFF_RECOVERY_MAIL_REJECTED"),_=>return Err("STAFF_RECOVERY_EMAIL_FAILED")}
        let accepted:Value=result.json().await.map_err(|_|"STAFF_RECOVERY_MAIL_UNCONFIRMED")?;
        if !accepted["id"].as_str().is_some_and(|id|!id.trim().is_empty()){return Err("STAFF_RECOVERY_MAIL_UNCONFIRMED");}
        Ok(())
    });
    let timeout=Box::pin(worker::Delay::from(std::time::Duration::from_secs(10)));
    let outcome=match futures_util::future::select(task,timeout).await{
        futures_util::future::Either::Left((result,_))=>result,
        futures_util::future::Either::Right((_,pending))=>{controller.abort();drop(pending);Err("STAFF_RECOVERY_EMAIL_FAILED")}
    };outcome
}
pub async fn dispatch(mut req:Request,env:&Env)->Result<Response>{
    if req.method()!=Method::Post{let mut r=fail("METHOD_NOT_ALLOWED",405)?;r.headers_mut().set("allow","POST")?;return Ok(r);}
    let fixtures=env.var("KEPLER_IDENTITY_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()==Some("local-fixtures-v1");
    let live=crate::PRODUCTION_READY&&env.var("KEPLER_IDENTITY_PROVIDER_MODE").ok().map(|v|v.to_string()).as_deref()==Some("live-v1");
    if !fixtures&&!live{return fail("IDENTITY_PREVIEW_DISABLED",503);}
    let owner=address(&raw(env,"IUMRAH_ADMIN_RECOVERY_EMAIL"));if !valid_email(&owner){return fail("STAFF_RECOVERY_OWNER_MISSING",503);}
    let secret=crate::staff_login_http::setting(env,"IUMRAH_SESSION_SECRET");if secret.encode_utf16().count()<32{return fail("STAFF_RECOVERY_SECURITY_MISSING",503);}
    let Ok(db)=env.d1("BOOKINGS_DB") else{return fail("STAFF_RECOVERY_DB_UNAVAILABLE",503);};
    let key=raw(env,"RESEND_API_KEY");if key.trim().is_empty(){return fail("STAFF_RECOVERY_MAIL_KEY_MISSING",503);}
    let from=raw(env,"IUMRAH_ADMIN_RECOVERY_FROM");let fallback=raw(env,"ACCOUNT_EMAIL_FROM");
    let sender=address(if !from.is_empty(){&from}else if !fallback.is_empty(){&fallback}else{"security@iumrah.app"});if !valid_email(&sender){return fail("STAFF_RECOVERY_SENDER_INVALID",503);}
    let start=req.path().ends_with("/start");
    if req.headers().get("content-length")?.and_then(|v|v.parse::<usize>().ok()).is_some_and(|n|n>16384){return fail("REQUEST_TOO_LARGE",413);}
    let bytes=req.bytes().await?;if bytes.len()>16384{return fail("REQUEST_TOO_LARGE",413);}
    let body:Value=serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if address(body["email"].as_str().unwrap_or(""))!=owner{return fail("STAFF_RECOVERY_INVALID_CONTACT",400);}
    if start{
        // Preview fixtures never send real messages.
        if !live{return fail("STAFF_RECOVERY_EMAIL_FAILED",503);}
        let t=now();let challenge=random_staff_hex().ok_or_else(entropy)?;let code=random_otp().ok_or_else(entropy)?;let digest=staff_recovery_digest(&secret,&owner,&challenge,&code).ok_or_else(entropy)?;
        db.prepare(INIT).run().await?;
        let issued=db.prepare(ISSUE).bind(&[s(&challenge),s(&digest),n(t+600000),n(t),n(t-3600000),n(t),n(t-3600000),n(t-60000),n(t-3600000)])?.first::<Value>(None).await?;
        if issued.is_none(){return fail("STAFF_RECOVERY_RATE_LIMIT",429);}
        if let Err(error)=deliver(key.trim(),&sender,&owner,&challenge,&code).await{db.prepare(CLEAR).bind(&[s(&challenge)])?.run().await?;return fail(error,503);}
        return Response::from_json(&json!({"ok":true,"challengeID":challenge,"expiresIn":600}));
    }
    let password=body["password"].as_str().unwrap_or("");
    if !(12..=128).contains(&password.encode_utf16().count())||password.trim().is_empty(){return fail("STAFF_RECOVERY_PASSWORD_POLICY",400);}
    let challenge=body["challengeID"].as_str().unwrap_or("");let code=body["code"].as_str().unwrap_or("");
    if !hex(challenge,48)||code.len()!=6||!code.bytes().all(|b|b.is_ascii_digit()){return fail("STAFF_RECOVERY_INVALID_CODE",400);}
    let t=now();let Some(state)=db.prepare(READ).first::<State>(None).await? else{return fail("STAFF_RECOVERY_INVALID_CODE",400);};
    if state.challenge_id.as_deref()!=Some(challenge)||state.code_hash.as_deref().unwrap_or("").is_empty()||state.expires_at<=t||state.attempts>=5{return fail("STAFF_RECOVERY_INVALID_CODE",400);}
    let digest=staff_recovery_digest(&secret,&owner,challenge,code).ok_or_else(entropy)?;
    if !secret_eq(state.code_hash.as_deref().unwrap_or(""),&digest){db.prepare(ATTEMPT).bind(&[s(challenge),n(t)])?.run().await?;return fail("STAFF_RECOVERY_INVALID_CODE",400);}
    let salt=random_staff_hex().ok_or_else(entropy)?;let hash=recovered_staff_password_digest(password,&salt,&secret).ok_or_else(entropy)?;
    let result=db.prepare(FINISH).bind(&[s(&salt),s(&hash),s(challenge),s(&digest),n(now())])?.first::<Value>(None).await?;
    if result.is_none(){return fail("STAFF_RECOVERY_INVALID_CODE",400);}
    Response::from_json(&json!({"ok":true}))
}
