//! Email password recovery, using canonical tables and a one-use transaction.
//! Real delivery remains blocked by the global production gate. Fixture mode
//! can confirm pre-seeded test challenges only; it cannot send real mail.
use crate::{PRODUCTION_READY,credential_http};
use kepler_identity::{legacy_password_digest,login_identifier,otp_digest,random_otp,random_token,secret_eq,sha256_hex,LoginIdentifier,MAX_PASSWORD_ITERATIONS};
use serde::Deserialize;
use serde_json::{json,Value};
use wasm_bindgen::JsValue;
use worker::{Env,Fetch,Headers,Method,Request,RequestInit,RequestRedirect,Response,Result};
pub const OWNER: &str = "SELECT e.pilgrim_id,e.email_display FROM iumrah_client_account_emails e JOIN iumrah_accounts a ON a.pilgrim_id=e.pilgrim_id WHERE e.email_normalized=?1 AND e.verified_at IS NOT NULL LIMIT 1";
pub const CREATE: &str = "INSERT INTO iumrah_client_email_challenges(id,purpose,pilgrim_id,email_normalized,email_display,code_salt,code_hash,code_iterations,attempts,max_attempts,expires_at,created_at,request_ip_hash) SELECT ?1,'reset_password',?2,?3,?4,?5,?6,?7,0,5,?8,?9,?10 WHERE EXISTS(SELECT 1 FROM iumrah_client_account_emails e JOIN iumrah_accounts a ON a.pilgrim_id=e.pilgrim_id WHERE e.pilgrim_id=?2 AND e.email_normalized=?3 AND e.verified_at IS NOT NULL) AND (SELECT COUNT(*) FROM iumrah_client_email_challenges WHERE purpose='reset_password' AND created_at>?11 AND (email_normalized=?3 OR (?10<>'' AND request_ip_hash=?10) OR pilgrim_id=?2))<5 RETURNING id";
pub const CANCEL: &str = "UPDATE iumrah_client_email_challenges SET consumed_at=?1 WHERE id=?2 AND purpose='reset_password' AND consumed_at IS NULL";
pub const READ: &str = "SELECT c.id,c.pilgrim_id,c.code_salt,c.code_hash,c.code_iterations FROM iumrah_client_email_challenges c JOIN iumrah_client_account_emails e ON e.pilgrim_id=c.pilgrim_id AND e.email_normalized=c.email_normalized JOIN iumrah_accounts a ON a.pilgrim_id=c.pilgrim_id WHERE c.id=?1 AND c.purpose='reset_password' AND c.consumed_at IS NULL AND c.expires_at>?2 AND c.attempts<c.max_attempts AND e.verified_at IS NOT NULL LIMIT 1";
pub const BAD_CODE: &str = "UPDATE iumrah_client_email_challenges SET attempts=attempts+1,consumed_at=CASE WHEN attempts+1>=max_attempts THEN ?1 ELSE consumed_at END WHERE id=?2 AND purpose='reset_password' AND code_hash=?3 AND consumed_at IS NULL AND expires_at>?1 AND attempts<max_attempts";
pub const MARK_RESET: &str = "INSERT INTO iumrah_client_security_audit(id,pilgrim_id,event_type,created_at) SELECT ?1,c.pilgrim_id,'password_reset_completed',?2 FROM iumrah_client_email_challenges c JOIN iumrah_client_account_emails e ON e.pilgrim_id=c.pilgrim_id AND e.email_normalized=c.email_normalized JOIN iumrah_accounts a ON a.pilgrim_id=c.pilgrim_id WHERE c.id=?3 AND c.pilgrim_id=?4 AND c.code_hash=?5 AND c.code_salt=?6 AND c.code_iterations=?7 AND c.purpose='reset_password' AND c.consumed_at IS NULL AND c.expires_at>?2 AND c.attempts<c.max_attempts AND e.verified_at IS NOT NULL RETURNING id";
pub const CONSUME_ALL: &str = "UPDATE iumrah_client_email_challenges SET consumed_at=?1 WHERE pilgrim_id=?2 AND purpose='reset_password' AND consumed_at IS NULL AND EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?3 AND pilgrim_id=?2)";
pub const REVOKE_ALL: &str = "UPDATE iumrah_account_sessions SET revoked_at=?1 WHERE pilgrim_id=?2 AND revoked_at IS NULL AND EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?3 AND pilgrim_id=?2)";
pub const CLEAR_PRIMARY: &str = "UPDATE iumrah_client_devices SET is_primary=0 WHERE pilgrim_id=?1 AND EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?2 AND pilgrim_id=?1)";
#[derive(Deserialize)]struct Owner{pilgrim_id:u64,email_display:String}
#[derive(Deserialize)]struct Challenge{id:String,pilgrim_id:u64,code_salt:String,code_hash:String,code_iterations:u32}
fn s(v:&str)->JsValue{JsValue::from_str(v)}
fn n(v:u64)->JsValue{JsValue::from_f64(v as f64)}
fn random()->Result<String>{random_token().ok_or_else(||worker::Error::RustError("entropy unavailable".into()))}
fn iso(ms:f64)->Result<String>{js_sys::Date::new(&JsValue::from_f64(ms)).to_iso_string().as_string().ok_or_else(||worker::Error::RustError("clock unavailable".into()))}
fn err(status:u16,error:&str)->Result<Response>{Ok(Response::from_json(&json!({"ok":false,"error":error}))?.with_status(status))}
pub fn is_path(path:&str)->bool{matches!(path,"/api/package/client/account/password/recovery/start"|"/api/package/client/account/password/recovery/confirm")}
async fn deliver(env:&Env,to:&str,code:&str,locale:&str)->Result<bool>{
    let key=env.secret("RESEND_API_KEY")?.to_string();let from=env.var("ACCOUNT_EMAIL_FROM").ok().map(|v|v.to_string()).filter(|v|!v.is_empty()).unwrap_or_else(||"security@iumrah.app".into());
    let reply=env.var("ACCOUNT_EMAIL_REPLY_TO").ok().map(|v|v.to_string()).filter(|v|!v.is_empty()).unwrap_or_else(||"support@iumrah.app".into());
    // Russian and English translations in this candidate. Other legacy locale
    // templates must be ported before production acceptance.
    let (subject,lead,warning)=if locale.starts_with("ru"){("Восстановление пароля iumrah","Ваш код восстановления:","Код действует 10 минут. Никому его не сообщайте.")}else{("Reset your iumrah password","Your recovery code:","This code expires in 10 minutes. Do not share it.")};
    let headers=Headers::new();headers.set("authorization",&format!("Bearer {key}"))?;headers.set("content-type","application/json")?;
    let payload=json!({"from":format!("iumrah <{from}>"),"to":[to],"reply_to":reply,"subject":subject,"text":format!("{lead}\n\n{code}\n\n{warning}")});
    let mut init=RequestInit::new();init.with_method(Method::Post).with_headers(headers).with_redirect(RequestRedirect::Error).with_body(Some(s(&payload.to_string())));
    let req=Request::new_with_init("https://api.resend.com/emails",&init)?;
    let controller=worker::AbortController::default();let signal=controller.signal();
    let fetch = Fetch::Request(req);
    let work=Box::pin(fetch.send_with_signal(&signal));let timeout=Box::pin(worker::Delay::from(std::time::Duration::from_secs(8)));
    // Drop the select temporary before the Fetch and AbortSignal it borrows.
    let outcome = match futures_util::future::select(work,timeout).await {
        futures_util::future::Either::Left((res,_))=>Ok((200..300).contains(&res?.status_code())),
        futures_util::future::Either::Right((_,pending))=>{controller.abort();drop(pending);Ok(false)}
    };
    outcome
}
pub async fn dispatch(mut req:Request,env:&Env)->Result<Response>{
    let start=req.path().ends_with("/start");if req.method().to_string()!="POST"{let mut r=err(405,"METHOD_NOT_ALLOWED")?;r.headers_mut().set("allow","POST")?;return Ok(r);}
    let fixtures=env.var("KEPLER_IDENTITY_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()==Some("local-fixtures-v1");
    let live=PRODUCTION_READY&&env.var("KEPLER_IDENTITY_PROVIDER_MODE").ok().map(|v|v.to_string()).as_deref()==Some("live-v1");
    if !fixtures&&!live{return err(503,"IDENTITY_PREVIEW_DISABLED");}if start&&!live{return err(503,"EMAIL_DELIVERY_NOT_CONFIGURED");}
    if start&&env.secret("RESEND_API_KEY").ok().is_none_or(|v|v.to_string().trim().is_empty()){return err(503,"EMAIL_DELIVERY_NOT_CONFIGURED");}
    if req.headers().get("content-length")?.and_then(|v|v.parse::<usize>().ok()).is_some_and(|n|n>16384){return err(413,"REQUEST_TOO_LARGE");}
    let bytes=req.bytes().await?;if bytes.len()>16384{return err(413,"REQUEST_TOO_LARGE");}let Ok(body)=serde_json::from_slice::<Value>(&bytes)else{return err(400,"INVALID_JSON")};
    let db=env.d1("HOTELS_DB")?;let ms=js_sys::Date::now();let now=iso(ms)?;
    if start{
        let id=format!("challenge-{}",random()?);let neutral=||Response::from_json(&json!({"ok":true,"challengeID":id}));
        let Some(LoginIdentifier::Email(email))=login_identifier(body["email"].as_str().unwrap_or(""))else{return neutral()};
        let Some(owner)=db.prepare(OWNER).bind(&[s(&email)])?.first::<Owner>(None).await?else{return neutral()};
        let pid=n(owner.pilgrim_id);let code=random_otp().ok_or_else(||worker::Error::RustError("entropy unavailable".into()))?;let salt=random()?;let digest=otp_digest(&code,&salt,MAX_PASSWORD_ITERATIONS).ok_or_else(||worker::Error::RustError("OTP digest unavailable".into()))?;
        let expires=iso(ms+600_000.0)?;let since=iso(ms-3_600_000.0)?;let ip=req.headers().get("cf-connecting-ip")?.unwrap_or_default();let ip_hash=if ip.is_empty(){String::new()}else{sha256_hex(&ip)};
        let row=db.prepare(CREATE).bind(&[s(&id),pid,s(&email),s(&owner.email_display),s(&salt),s(&digest),n(MAX_PASSWORD_ITERATIONS as u64),s(&expires),s(&now),s(&ip_hash),s(&since)])?.first::<Value>(None).await?;
        if row.is_none(){return err(429,"EMAIL_RATE_LIMITED");}
        if !deliver(env,&owner.email_display,&code,body["locale"].as_str().unwrap_or("en")).await.unwrap_or(false){db.prepare(CANCEL).bind(&[s(&iso(js_sys::Date::now())?),s(&id)])?.run().await?;return err(503,"EMAIL_DELIVERY_UNAVAILABLE");}
        return Response::from_json(&json!({"ok":true,"challengeID":id,"expiresAt":expires}));
    }
    let password=body["newPassword"].as_str().unwrap_or("");if !(8..=128).contains(&password.encode_utf16().count()){return err(400,"PASSWORD_TOO_WEAK");}
    let id=body["challengeID"].as_str().unwrap_or("").trim();let code=body["code"].as_str().unwrap_or("").trim();
    if id.is_empty()||id.len()>100||code.len()!=6||!code.bytes().all(|b|b.is_ascii_digit()){return err(400,"VERIFICATION_CODE_INVALID");}
    let Some(row)=db.prepare(READ).bind(&[s(id),s(&now)])?.first::<Challenge>(None).await?else{return err(400,"VERIFICATION_CODE_INVALID")};
    let Some(digest)=otp_digest(code,&row.code_salt,row.code_iterations)else{return err(400,"VERIFICATION_CODE_INVALID")};
    if !secret_eq(&digest,&row.code_hash){db.prepare(BAD_CODE).bind(&[s(&now),s(&row.id),s(&row.code_hash)])?.run().await?;return err(400,"VERIFICATION_CODE_INVALID");}
    let audit=format!("audit-{}",random()?);let salt=random()?;let hash=legacy_password_digest(password,&salt,MAX_PASSWORD_ITERATIONS).ok_or_else(||worker::Error::RustError("password digest unavailable".into()))?;let pid=n(row.pilgrim_id);let now=iso(js_sys::Date::now())?;
    let batch=vec![db.prepare(MARK_RESET).bind(&[s(&audit),s(&now),s(&row.id),pid.clone(),s(&row.code_hash),s(&row.code_salt),n(row.code_iterations as u64)])?,db.prepare(credential_http::CHANGE).bind(&[s(&salt),s(&hash),n(MAX_PASSWORD_ITERATIONS as u64),s(&now),pid.clone(),s(&audit)])?,db.prepare(CONSUME_ALL).bind(&[s(&now),pid.clone(),s(&audit)])?,db.prepare(REVOKE_ALL).bind(&[s(&now),pid.clone(),s(&audit)])?,db.prepare(CLEAR_PRIMARY).bind(&[pid.clone(),s(&audit)])?,db.prepare(credential_http::REVOKE_PROOFS).bind(&[s(&now),pid,s(&audit)])?];
    let result=db.batch(batch).await?;if result.first().ok_or_else(||worker::Error::RustError("missing transaction result".into()))?.results::<Value>()?.len()!=1{return err(400,"VERIFICATION_CODE_INVALID");}
    Response::from_json(&json!({"ok":true,"iumrahID":format!("{:08}",row.pilgrim_id),"sessionsRevoked":true}))
}
