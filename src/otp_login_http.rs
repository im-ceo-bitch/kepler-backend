//! Passwordless account login ported from client-account-security.ts.
//! Same D1 tables; no live provider calls until production cutover.
use crate::{login, PRODUCTION_READY};
use kepler_identity::{contact::{challenge_id,challenge_salt,clean,normalize_email,normalize_phone,valid_uzbek_phone},otp_digest,random_otp,random_token,secret_eq,sha256_hex,LoginDevice,Pilgrim,MAX_PASSWORD_ITERATIONS};
use serde::Deserialize;
use serde_json::{json,Value};
use wasm_bindgen::JsValue;
use worker::{Env,Request,Response,Result};
pub const EMAIL_OWNER: &str = "SELECT e.pilgrim_id,e.email_display AS display FROM iumrah_client_account_emails e JOIN iumrah_accounts a ON a.pilgrim_id=e.pilgrim_id WHERE e.email_normalized=?1 AND e.verified_at IS NOT NULL LIMIT 1";
pub const SMS_OWNER: &str = "SELECT a.pilgrim_id,?1 AS display FROM iumrah_accounts a JOIN pilgrims p ON p.id=a.pilgrim_id WHERE (EXISTS(SELECT 1 FROM iumrah_client_account_phones t WHERE t.pilgrim_id=a.pilgrim_id AND t.phone_normalized=?1 AND t.verified_at IS NOT NULL) OR (NOT EXISTS(SELECT 1 FROM iumrah_client_account_phones t WHERE t.pilgrim_id=a.pilgrim_id OR t.phone_normalized=?1) AND REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(COALESCE(p.phone,''),' ',''),'-',''),'(',''),')',''),'+','')=SUBSTR(?1,2) AND (SELECT COUNT(*) FROM pilgrims p JOIN iumrah_accounts a ON a.pilgrim_id=p.id WHERE REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(COALESCE(p.phone,''),' ',''),'-',''),'(',''),')',''),'+','')=SUBSTR(?1,2))=1)) LIMIT 1";
pub const EMAIL_CREATE: &str = "INSERT INTO iumrah_client_email_challenges(id,purpose,pilgrim_id,email_normalized,email_display,code_salt,code_hash,code_iterations,attempts,max_attempts,expires_at,created_at,request_ip_hash) SELECT ?1,'verify_email',a.pilgrim_id,?3,?4,?5,?6,100000,0,5,?7,?8,?9 FROM iumrah_accounts a JOIN pilgrims p ON p.id=a.pilgrim_id WHERE a.pilgrim_id=?2 AND EXISTS(SELECT 1 FROM iumrah_client_account_emails e WHERE e.pilgrim_id=a.pilgrim_id AND e.email_normalized=?3 AND e.verified_at IS NOT NULL) AND (SELECT COUNT(*) FROM iumrah_client_email_challenges WHERE purpose='verify_email' AND created_at>?10 AND (email_normalized=?3 OR (?9<>'' AND request_ip_hash=?9) OR pilgrim_id=?2))<5 RETURNING id";
pub const EMAIL_READ: &str = "SELECT c.id,c.pilgrim_id,c.email_normalized AS normalized,c.email_display AS display,c.code_salt,c.code_hash,c.code_iterations FROM iumrah_client_email_challenges c JOIN iumrah_accounts a ON a.pilgrim_id=c.pilgrim_id JOIN pilgrims p ON p.id=a.pilgrim_id WHERE c.id=?1 AND c.expires_at>?2 AND c.purpose='verify_email' AND c.id LIKE 'challenge-login-%' AND c.consumed_at IS NULL AND c.attempts<c.max_attempts AND EXISTS(SELECT 1 FROM iumrah_client_account_emails e WHERE e.pilgrim_id=a.pilgrim_id AND e.email_normalized=c.email_normalized AND e.verified_at IS NOT NULL) LIMIT 1";
pub const EMAIL_BAD: &str = "UPDATE iumrah_client_email_challenges AS c SET attempts=attempts+1,consumed_at=CASE WHEN attempts+1>=max_attempts THEN ?2 ELSE consumed_at END WHERE c.id=?1 AND c.expires_at>?2 AND c.code_hash=?3 AND c.purpose='verify_email' AND c.id LIKE 'challenge-login-%' AND c.consumed_at IS NULL AND c.attempts<c.max_attempts";
pub const EMAIL_ISSUE: &str = "INSERT INTO iumrah_account_sessions(token_hash,pilgrim_id,created_at,expires_at,last_used_at) SELECT ?1,a.pilgrim_id,?2,?3,?2 FROM iumrah_client_email_challenges c JOIN iumrah_accounts a ON a.pilgrim_id=c.pilgrim_id JOIN pilgrims p ON p.id=a.pilgrim_id WHERE c.id=?4 AND c.pilgrim_id=?5 AND c.code_hash=?6 AND c.code_salt=?7 AND c.code_iterations=?8 AND c.email_normalized=?9 AND c.email_display=?10 AND c.expires_at>?2 AND c.purpose='verify_email' AND c.id LIKE 'challenge-login-%' AND c.consumed_at IS NULL AND c.attempts<c.max_attempts AND EXISTS(SELECT 1 FROM iumrah_client_account_emails e WHERE e.pilgrim_id=a.pilgrim_id AND e.email_normalized=c.email_normalized AND e.verified_at IS NOT NULL) AND NOT EXISTS(SELECT 1 FROM iumrah_client_devices d WHERE d.pilgrim_id=a.pilgrim_id AND d.installation_id=?11 AND d.secret_hash<>?12)";
pub const EMAIL_CONSUME: &str = "UPDATE iumrah_client_email_challenges AS c SET consumed_at=?1 WHERE c.id=?2 AND c.pilgrim_id=?3 AND c.purpose='verify_email' AND c.id LIKE 'challenge-login-%' AND c.consumed_at IS NULL AND c.attempts<c.max_attempts AND EXISTS(SELECT 1 FROM iumrah_account_sessions WHERE token_hash=?4 AND pilgrim_id=?3)";
pub const EMAIL_CANCEL: &str = "UPDATE iumrah_client_email_challenges AS c SET consumed_at=?1 WHERE c.id=?2 AND c.purpose='verify_email' AND c.id LIKE 'challenge-login-%' AND c.consumed_at IS NULL";
pub const SMS_CREATE: &str = "INSERT INTO iumrah_client_sms_challenges(id,purpose,pilgrim_id,phone_normalized,phone_display,code_salt,code_hash,code_iterations,attempts,max_attempts,expires_at,created_at,request_ip_hash) SELECT ?1,'login_phone',a.pilgrim_id,?3,?4,?5,?6,100000,0,5,?7,?8,?9 FROM iumrah_accounts a JOIN pilgrims p ON p.id=a.pilgrim_id WHERE a.pilgrim_id=?2 AND (EXISTS(SELECT 1 FROM iumrah_client_account_phones t WHERE t.pilgrim_id=a.pilgrim_id AND t.phone_normalized=?3 AND t.verified_at IS NOT NULL) OR (NOT EXISTS(SELECT 1 FROM iumrah_client_account_phones t WHERE t.pilgrim_id=a.pilgrim_id OR t.phone_normalized=?3) AND REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(COALESCE(p.phone,''),' ',''),'-',''),'(',''),')',''),'+','')=SUBSTR(?3,2) AND (SELECT COUNT(*) FROM pilgrims p JOIN iumrah_accounts a ON a.pilgrim_id=p.id WHERE REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(COALESCE(p.phone,''),' ',''),'-',''),'(',''),')',''),'+','')=SUBSTR(?3,2))=1)) AND (SELECT COUNT(*) FROM iumrah_client_sms_challenges WHERE purpose='login_phone' AND created_at>?10 AND (phone_normalized=?3 OR (?9<>'' AND request_ip_hash=?9) OR pilgrim_id=?2))<5 RETURNING id";
pub const SMS_READ: &str = "SELECT c.id,c.pilgrim_id,c.phone_normalized AS normalized,c.phone_display AS display,c.code_salt,c.code_hash,c.code_iterations FROM iumrah_client_sms_challenges c JOIN iumrah_accounts a ON a.pilgrim_id=c.pilgrim_id JOIN pilgrims p ON p.id=a.pilgrim_id WHERE c.id=?1 AND c.expires_at>?2 AND c.purpose='login_phone' AND c.consumed_at IS NULL AND c.attempts<c.max_attempts AND (EXISTS(SELECT 1 FROM iumrah_client_account_phones t WHERE t.pilgrim_id=a.pilgrim_id AND t.phone_normalized=c.phone_normalized AND t.verified_at IS NOT NULL) OR (NOT EXISTS(SELECT 1 FROM iumrah_client_account_phones t WHERE t.pilgrim_id=a.pilgrim_id OR t.phone_normalized=c.phone_normalized) AND REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(COALESCE(p.phone,''),' ',''),'-',''),'(',''),')',''),'+','')=SUBSTR(c.phone_normalized,2) AND (SELECT COUNT(*) FROM pilgrims p JOIN iumrah_accounts a ON a.pilgrim_id=p.id WHERE REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(COALESCE(p.phone,''),' ',''),'-',''),'(',''),')',''),'+','')=SUBSTR(c.phone_normalized,2))=1)) LIMIT 1";
pub const SMS_BAD: &str = "UPDATE iumrah_client_sms_challenges AS c SET attempts=attempts+1,consumed_at=CASE WHEN attempts+1>=max_attempts THEN ?2 ELSE consumed_at END WHERE c.id=?1 AND c.expires_at>?2 AND c.code_hash=?3 AND c.purpose='login_phone' AND c.consumed_at IS NULL AND c.attempts<c.max_attempts";
pub const SMS_ISSUE: &str = "INSERT INTO iumrah_account_sessions(token_hash,pilgrim_id,created_at,expires_at,last_used_at) SELECT ?1,a.pilgrim_id,?2,?3,?2 FROM iumrah_client_sms_challenges c JOIN iumrah_accounts a ON a.pilgrim_id=c.pilgrim_id JOIN pilgrims p ON p.id=a.pilgrim_id WHERE c.id=?4 AND c.pilgrim_id=?5 AND c.code_hash=?6 AND c.code_salt=?7 AND c.code_iterations=?8 AND c.phone_normalized=?9 AND c.phone_display=?10 AND c.expires_at>?2 AND c.purpose='login_phone' AND c.consumed_at IS NULL AND c.attempts<c.max_attempts AND (EXISTS(SELECT 1 FROM iumrah_client_account_phones t WHERE t.pilgrim_id=a.pilgrim_id AND t.phone_normalized=c.phone_normalized AND t.verified_at IS NOT NULL) OR (NOT EXISTS(SELECT 1 FROM iumrah_client_account_phones t WHERE t.pilgrim_id=a.pilgrim_id OR t.phone_normalized=c.phone_normalized) AND REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(COALESCE(p.phone,''),' ',''),'-',''),'(',''),')',''),'+','')=SUBSTR(c.phone_normalized,2) AND (SELECT COUNT(*) FROM pilgrims p JOIN iumrah_accounts a ON a.pilgrim_id=p.id WHERE REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(COALESCE(p.phone,''),' ',''),'-',''),'(',''),')',''),'+','')=SUBSTR(c.phone_normalized,2))=1)) AND NOT EXISTS(SELECT 1 FROM iumrah_client_devices d WHERE d.pilgrim_id=a.pilgrim_id AND d.installation_id=?11 AND d.secret_hash<>?12)";
pub const SMS_CONSUME: &str = "UPDATE iumrah_client_sms_challenges AS c SET consumed_at=?1 WHERE c.id=?2 AND c.pilgrim_id=?3 AND c.purpose='login_phone' AND c.consumed_at IS NULL AND c.attempts<c.max_attempts AND EXISTS(SELECT 1 FROM iumrah_account_sessions WHERE token_hash=?4 AND pilgrim_id=?3)";
pub const SMS_CANCEL: &str = "UPDATE iumrah_client_sms_challenges AS c SET consumed_at=?1,provider_status='failed' WHERE c.id=?2 AND c.purpose='login_phone' AND c.consumed_at IS NULL";
pub const SMS_DELIVERED: &str = "UPDATE iumrah_client_sms_challenges SET provider_sms_id=?1,provider_request_id=?2,provider_status=?3 WHERE id=?4 AND purpose='login_phone' AND consumed_at IS NULL";
pub const START_AUDIT: &str = "INSERT INTO iumrah_client_security_audit(id,pilgrim_id,event_type,created_at) VALUES(?1,?2,?3,?4)";
pub const SMS_LINK: &str = "INSERT INTO iumrah_client_account_phones(pilgrim_id,phone_normalized,phone_display,verified_at,updated_at) SELECT ?1,?2,?3,?4,?4 WHERE EXISTS(SELECT 1 FROM iumrah_account_sessions WHERE token_hash=?5 AND pilgrim_id=?1) AND NOT EXISTS(SELECT 1 FROM iumrah_client_account_phones WHERE pilgrim_id=?1) RETURNING pilgrim_id";
pub const SMS_PROFILE: &str = "UPDATE pilgrims SET phone=?2,updated_at=?3 WHERE id=?1 AND EXISTS(SELECT 1 FROM iumrah_account_sessions WHERE token_hash=?4 AND pilgrim_id=?1) AND NOT EXISTS(SELECT 1 FROM iumrah_client_account_phones WHERE pilgrim_id=?1)";
pub const SMS_CONSUME_OTHER: &str = "UPDATE iumrah_client_sms_challenges SET consumed_at=?1 WHERE pilgrim_id=?2 AND id<>?3 AND consumed_at IS NULL AND EXISTS(SELECT 1 FROM iumrah_account_sessions WHERE token_hash=?4 AND pilgrim_id=?2) AND NOT EXISTS(SELECT 1 FROM iumrah_client_account_phones WHERE pilgrim_id=?2)";
pub const DEVICE_LOCATION: &str = "UPDATE iumrah_client_devices SET last_city=?1,last_region=?2,last_country=?3 WHERE pilgrim_id=?4 AND id=(SELECT device_id FROM iumrah_client_session_bindings WHERE token_hash=?5 AND pilgrim_id=?4)";
pub const SESSION_LOCATION: &str = "UPDATE iumrah_client_session_bindings SET last_city=?1,last_region=?2,last_country=?3 WHERE pilgrim_id=?4 AND token_hash=?5";
pub const SUCCESS: &str = "UPDATE iumrah_accounts SET last_login_at=?1 WHERE pilgrim_id=?2 AND EXISTS(SELECT 1 FROM iumrah_client_session_bindings WHERE token_hash=?3 AND pilgrim_id=?2)";
pub const AUDIT: &str = "INSERT INTO iumrah_client_security_audit(id,pilgrim_id,event_type,actor_session_id,target_session_id,created_at) SELECT ?1,pilgrim_id,?2,session_id,session_id,?3 FROM iumrah_client_session_bindings WHERE token_hash=?4 AND pilgrim_id=?5";

#[derive(Clone,Copy)]
struct Queries {owner:&'static str,create:&'static str,read:&'static str,bad:&'static str,issue:&'static str,consume:&'static str,cancel:&'static str}
const EMAIL:Queries=Queries{owner:EMAIL_OWNER,create:EMAIL_CREATE,read:EMAIL_READ,bad:EMAIL_BAD,issue:EMAIL_ISSUE,consume:EMAIL_CONSUME,cancel:EMAIL_CANCEL};
const SMS:Queries=Queries{owner:SMS_OWNER,create:SMS_CREATE,read:SMS_READ,bad:SMS_BAD,issue:SMS_ISSUE,consume:SMS_CONSUME,cancel:SMS_CANCEL};
#[derive(Deserialize)] struct Owner{pilgrim_id:u64,display:String}
#[derive(Deserialize)] struct Challenge{id:String,pilgrim_id:u64,normalized:String,display:String,code_salt:String,code_hash:String,code_iterations:u32}
#[derive(Deserialize)] struct Device{secret_hash:String}
fn s(v:&str)->JsValue{JsValue::from_str(v)}
fn n(v:u64)->JsValue{JsValue::from_f64(v as f64)}
fn entropy()->worker::Error{worker::Error::RustError("entropy unavailable".into())}
fn random()->Result<String>{random_token().ok_or_else(entropy)}
fn iso(ms:f64)->Result<String>{js_sys::Date::new(&JsValue::from_f64(ms)).to_iso_string().as_string().ok_or_else(||worker::Error::RustError("clock unavailable".into()))}
fn err(status:u16,error:&str)->Result<Response>{Ok(Response::from_json(&json!({"ok":false,"error":error}))?.with_status(status))}
pub fn is_path(path:&str)->bool{matches!(path,"/api/package/client/account/login/email/start"|"/api/package/client/account/login/email/confirm"|"/api/package/client/account/login/sms/start"|"/api/package/client/account/login/sms/confirm")}

pub async fn dispatch(mut req:Request,env:&Env)->Result<Response>{
    let path=req.path();let sms=path.contains("/sms/");let start=path.ends_with("/start");let q=if sms{SMS}else{EMAIL};
    let event=if sms{"phone_sign_in"}else{"email_sign_in"};
    let unconfigured=if sms{"SMS_DELIVERY_NOT_CONFIGURED"}else{"EMAIL_DELIVERY_NOT_CONFIGURED"};
    let missing=if sms{"PHONE_ACCOUNT_NOT_FOUND"}else{"EMAIL_ACCOUNT_NOT_FOUND"};
    if req.method().to_string()!="POST"{let mut r=err(405,"METHOD_NOT_ALLOWED")?;r.headers_mut().set("allow","POST")?;return Ok(r);}
    let fixtures=env.var("KEPLER_IDENTITY_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()==Some("local-fixtures-v1");
    let live=(PRODUCTION_READY||crate::client_runtime::live(env))&&env.var("KEPLER_IDENTITY_PROVIDER_MODE").ok().map(|v|v.to_string()).as_deref()==Some("live-v1");
    if !fixtures&&!live{return err(503,"IDENTITY_PREVIEW_DISABLED");}
    if req.headers().get("content-length")?.and_then(|v|v.parse::<usize>().ok()).is_some_and(|v|v>16384){return err(413,"REQUEST_TOO_LARGE");}
    let bytes=req.bytes().await?;if bytes.len()>16384{return err(413,"REQUEST_TOO_LARGE");}
    let body=serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
    let db=env.d1("HOTELS_DB")?;
    if start{
        let normalized=if sms{
            let phone=normalize_phone(body["phone"].as_str().unwrap_or(""));
            if !phone.starts_with("+998"){return err(400,"SMS_COUNTRY_UNSUPPORTED");}
            if !valid_uzbek_phone(&phone){return err(400,"PHONE_INVALID");}phone
        }else{let Some(email)=normalize_email(body["email"].as_str().unwrap_or(""))else{return err(400,"EMAIL_INVALID")};email};
        let Some(owner)=db.prepare(q.owner).bind(&[s(&normalized)])?.first::<Owner>(None).await?else{return err(404,missing)};
        if !live||!crate::contact_delivery::configured(env,sms){return err(503,unconfigured);}
        let raw_id=challenge_id(sms).ok_or_else(entropy)?;
        let id=if sms{raw_id}else{format!("challenge-login-{}",raw_id.trim_start_matches("challenge-"))};
        let code=random_otp().ok_or_else(entropy)?;let salt=challenge_salt().ok_or_else(entropy)?;
        let digest=otp_digest(&code,&salt,MAX_PASSWORD_ITERATIONS).ok_or_else(entropy)?;
        let ms=js_sys::Date::now();let now=iso(ms)?;let expires=iso(ms+600_000.0)?;let since=iso(ms-3_600_000.0)?;
        let ip=clean(&req.headers().get("cf-connecting-ip")?.unwrap_or_default(),80);let ip_hash=if ip.is_empty(){String::new()}else{sha256_hex(&ip)};
        let pid=n(owner.pilgrim_id);
        let args=[s(&id),pid.clone(),s(&normalized),s(&owner.display),s(&salt),s(&digest),s(&expires),s(&now),s(&ip_hash),s(&since)];
        if db.prepare(q.create).bind(&args)?.first::<Value>(None).await?.is_none(){
            let current=db.prepare(q.owner).bind(&[s(&normalized)])?.first::<Owner>(None).await?;
            if current.is_none_or(|v|v.pilgrim_id!=owner.pilgrim_id){return err(404,missing);}
            return err(429,if sms{"SMS_RATE_LIMITED"}else{"EMAIL_RATE_LIMITED"});
        }
        let delivered=if sms{
            match crate::contact_delivery::sms(env,&normalized,&code).await{
                Ok(Some(d))=>db.prepare(SMS_DELIVERED).bind(&[d.sms_id.as_deref().map(s).unwrap_or(JsValue::NULL),d.request_id.as_deref().map(s).unwrap_or(JsValue::NULL),s(&d.status),s(&id)])?.run().await.is_ok(),_=>false
            }
        }else{crate::contact_delivery::email(env,&owner.display,&code,body["locale"].as_str().unwrap_or(""),false).await.unwrap_or(false)};
        if !delivered{db.prepare(q.cancel).bind(&[s(&iso(js_sys::Date::now())?),s(&id)])?.run().await?;return err(503,if sms{"SMS_DELIVERY_UNAVAILABLE"}else{"EMAIL_DELIVERY_UNAVAILABLE"});}
        db.prepare(START_AUDIT).bind(&[s(&format!("audit-{}",random()?)),pid,s(&format!("{event}_code_sent")),s(&iso(js_sys::Date::now())?)])?.run().await?;
        return if sms{Response::from_json(&json!({"ok":true,"challengeID":id,"expiresAt":expires,"phone":normalized}))}else{Response::from_json(&json!({"ok":true,"challengeID":id,"expiresAt":expires}))};
    }
    let id=clean(body["challengeID"].as_str().unwrap_or(""),if sms{120}else{100});let code=clean(body["code"].as_str().unwrap_or(""),12);
    if id.is_empty()||code.len()!=6||!code.bytes().all(|b|b.is_ascii_digit()){return err(400,"VERIFICATION_CODE_INVALID");}
    let now=iso(js_sys::Date::now())?;
    let Some(row)=db.prepare(q.read).bind(&[s(&id),s(&now)])?.first::<Challenge>(None).await?else{return err(400,"VERIFICATION_CODE_INVALID")};
    let Some(digest)=otp_digest(&code,&row.code_salt,row.code_iterations)else{return err(400,"VERIFICATION_CODE_INVALID")};
    if !secret_eq(&digest,&row.code_hash){db.prepare(q.bad).bind(&[s(&row.id),s(&iso(js_sys::Date::now())?),s(&row.code_hash)])?.run().await?;return err(400,"VERIFICATION_CODE_INVALID");}
    let Some(d)=serde_json::from_value::<LoginDevice>(body["device"].clone()).ok().and_then(LoginDevice::normalize)else{return err(400,"INVALID_DEVICE_CREDENTIALS")};
    let pid=n(row.pilgrim_id);let dh=sha256_hex(&d.secret);
    let existing=db.prepare(login::DEVICE).bind(&[pid.clone(),s(&d.installation_id)])?.first::<Device>(None).await?;
    if existing.is_some_and(|r|!secret_eq(&r.secret_hash,&dh)){return err(403,"DEVICE_ID_CONFLICT");}
    let city=clean(&req.cf().and_then(|cf|cf.city()).unwrap_or_default(),100);
    let region=clean(&req.cf().and_then(|cf|cf.region()).unwrap_or_default(),120);
    let country=clean(&req.cf().and_then(|cf|cf.country()).unwrap_or_default(),8);
    let ms=js_sys::Date::now();let now=iso(ms)?;let exp=iso(ms+90.0*86_400_000.0)?;
    let token=random()?;let th=sha256_hex(&token);let device_id=format!("device-{}",random()?);let session_id=format!("session-{}",random()?);let audit_id=format!("audit-{}",random()?);
    // One D1 batch. Session insertion rechecks challenge, identity ownership and device
    // secret; every subsequent mutation is gated by the newly inserted token hash.
    let mut batch=vec![db.prepare(q.issue).bind(&[s(&th),s(&now),s(&exp),s(&row.id),pid.clone(),s(&row.code_hash),s(&row.code_salt),n(row.code_iterations as u64),s(&row.normalized),s(&row.display),s(&d.installation_id),s(&dh)])?];
    if sms{
        batch.push(db.prepare(SMS_PROFILE).bind(&[pid.clone(),s(&row.display),s(&now),s(&th)])?);
        batch.push(db.prepare(SMS_CONSUME_OTHER).bind(&[s(&now),pid.clone(),s(&row.id),s(&th)])?);
        batch.push(db.prepare(SMS_LINK).bind(&[pid.clone(),s(&row.normalized),s(&row.display),s(&now),s(&th)])?);
    }
    batch.extend([
        db.prepare(q.consume).bind(&[s(&now),s(&row.id),pid.clone(),s(&th)])?,
        db.prepare(login::UPSERT_DEVICE).bind(&[s(&device_id),pid.clone(),s(&d.installation_id),s(&dh),s(&d.name),s(&d.model),s(&d.platform),s(&d.os_version),s(&d.app_version),s(&d.locale),s(&now),s(&th)])?,
        db.prepare(login::RETIRE).bind(&[s(&now),pid.clone(),s(&th),s(&d.installation_id)])?,
        db.prepare(login::ROTATE).bind(&[s(&th),s(&now),pid.clone(),s(&d.installation_id)])?,
        db.prepare(login::BIND).bind(&[s(&session_id),s(&th),pid.clone(),s(&now),s(&d.installation_id),s(&dh)])?,
        db.prepare(DEVICE_LOCATION).bind(&[s(&city),s(&region),s(&country),pid.clone(),s(&th)])?,
        db.prepare(SESSION_LOCATION).bind(&[s(&city),s(&region),s(&country),pid.clone(),s(&th)])?,
        db.prepare(SUCCESS).bind(&[s(&now),pid.clone(),s(&th)])?,
        db.prepare(AUDIT).bind(&[s(&audit_id),s(event),s(&now),s(&th),pid.clone()])?,
        db.prepare(login::FINISH).bind(&[s(&th),pid,s(&d.installation_id),s(&dh)])?,
    ]);
    let result=db.batch(batch).await?;
    let Some(profile)=result.last().ok_or_else(||worker::Error::RustError("missing transaction result".into()))?.results::<Pilgrim>()?.into_iter().next()else{return err(400,"VERIFICATION_CODE_INVALID")};
    Response::from_json(&json!({"ok":true,"account":profile.profile(false),"session":{"token":token,"expiresAt":exp}}))
}
