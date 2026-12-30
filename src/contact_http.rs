//! Legacy contact-change routes. Mutations remain isolated until production cutover.
use crate::{storage::Storage, PRODUCTION_READY};
use kepler_identity::{bearer,contact::{challenge_id,challenge_salt,clean,normalize_email,normalize_phone,valid_uzbek_phone},otp_digest,random_otp,random_token,secret_eq,sha256_hex,MAX_PASSWORD_ITERATIONS};
use serde::Deserialize;
use serde_json::{json,Value};
use wasm_bindgen::JsValue;
use worker::{Env,Request,Response,Result};
pub const EMAIL_CREATE: &str = "INSERT INTO iumrah_client_email_challenges(id,purpose,pilgrim_id,email_normalized,email_display,code_salt,code_hash,code_iterations,attempts,max_attempts,expires_at,created_at,request_ip_hash) SELECT ?1,'verify_email',?2,?3,?4,?5,?6,100000,0,5,?7,?8,?9 WHERE EXISTS(SELECT 1 FROM iumrah_account_sessions s JOIN iumrah_client_session_bindings b ON b.token_hash=s.token_hash AND b.pilgrim_id=s.pilgrim_id JOIN iumrah_client_devices d ON d.id=b.device_id AND d.pilgrim_id=s.pilgrim_id JOIN iumrah_client_security_proofs p ON p.session_id=b.session_id AND p.pilgrim_id=s.pilgrim_id WHERE s.pilgrim_id=?2 AND s.token_hash=?10 AND s.revoked_at IS NULL AND s.expires_at>?8 AND d.id=?11 AND d.secret_hash=?12 AND d.revoked_at IS NULL AND p.proof_hash=?13 AND p.purpose='contact_change' AND p.consumed_at IS NULL AND p.expires_at>?8) AND (SELECT COUNT(*) FROM iumrah_client_email_challenges WHERE purpose='verify_email' AND created_at>?14 AND (email_normalized=?3 OR (?9<>'' AND request_ip_hash=?9) OR pilgrim_id=?2))<5 RETURNING id";
pub const EMAIL_READ: &str = "SELECT id,email_normalized AS normalized,email_display AS display,code_salt,code_hash,code_iterations FROM iumrah_client_email_challenges WHERE id=?1 AND id NOT LIKE 'challenge-login-%' AND id NOT LIKE 'challenge-register-%' AND id NOT LIKE 'challenge-activate-%' AND id NOT LIKE 'challenge-recovery-%' AND pilgrim_id=?2 AND purpose='verify_email' AND consumed_at IS NULL AND expires_at>?3 AND attempts<max_attempts LIMIT 1";
pub const EMAIL_BAD: &str = "UPDATE iumrah_client_email_challenges SET attempts=attempts+1,consumed_at=CASE WHEN attempts+1>=max_attempts THEN ?3 ELSE consumed_at END WHERE id=?1 AND id NOT LIKE 'challenge-login-%' AND id NOT LIKE 'challenge-register-%' AND id NOT LIKE 'challenge-activate-%' AND id NOT LIKE 'challenge-recovery-%' AND pilgrim_id=?2 AND purpose='verify_email' AND consumed_at IS NULL AND expires_at>?3 AND attempts<max_attempts AND code_hash=?4";
pub const EMAIL_AUTHORIZE: &str = "INSERT INTO iumrah_client_security_audit(id,pilgrim_id,event_type,actor_session_id,created_at) SELECT ?1,?2,'login_email_verified',b.session_id,?8 FROM iumrah_client_session_bindings b WHERE b.token_hash=?10 AND b.pilgrim_id=?2 AND EXISTS(SELECT 1 FROM iumrah_account_sessions s JOIN iumrah_client_session_bindings b ON b.token_hash=s.token_hash AND b.pilgrim_id=s.pilgrim_id JOIN iumrah_client_devices d ON d.id=b.device_id AND d.pilgrim_id=s.pilgrim_id JOIN iumrah_client_security_proofs p ON p.session_id=b.session_id AND p.pilgrim_id=s.pilgrim_id WHERE s.pilgrim_id=?2 AND s.token_hash=?10 AND s.revoked_at IS NULL AND s.expires_at>?8 AND d.id=?11 AND d.secret_hash=?12 AND d.revoked_at IS NULL AND p.proof_hash=?13 AND p.purpose='contact_change' AND p.consumed_at IS NULL AND p.expires_at>?8) AND EXISTS(SELECT 1 FROM iumrah_client_email_challenges WHERE id=?5 AND id NOT LIKE 'challenge-login-%' AND id NOT LIKE 'challenge-register-%' AND id NOT LIKE 'challenge-activate-%' AND id NOT LIKE 'challenge-recovery-%' AND pilgrim_id=?2 AND purpose='verify_email' AND email_normalized=?3 AND email_display=?4 AND code_hash=?6 AND code_salt=?7 AND code_iterations=?9 AND consumed_at IS NULL AND expires_at>?8 AND attempts<max_attempts) AND NOT EXISTS(SELECT 1 FROM iumrah_client_account_emails WHERE email_normalized=?3 AND pilgrim_id<>?2) RETURNING id";
pub const EMAIL_LINK: &str = "INSERT INTO iumrah_client_account_emails(pilgrim_id,email_normalized,email_display,verified_at,updated_at) SELECT ?1,?2,?3,?4,?4 WHERE EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?5 AND pilgrim_id=?1) ON CONFLICT(pilgrim_id) DO UPDATE SET email_normalized=excluded.email_normalized,email_display=excluded.email_display,verified_at=excluded.verified_at,updated_at=excluded.updated_at";
pub const EMAIL_PROFILE: &str = "UPDATE pilgrims SET email=?2,updated_at=?3 WHERE id=?1 AND EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?4 AND pilgrim_id=?1)";
pub const EMAIL_CONSUME: &str = "UPDATE iumrah_client_email_challenges SET consumed_at=?2 WHERE pilgrim_id=?1 AND consumed_at IS NULL AND purpose='verify_email' AND EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?3 AND pilgrim_id=?1)";
pub const EMAIL_COLLISION: &str = "SELECT pilgrim_id FROM iumrah_client_account_emails WHERE email_normalized=?1 AND pilgrim_id<>?2 LIMIT 1";
pub const EMAIL_CANCEL: &str = "UPDATE iumrah_client_email_challenges SET consumed_at=?1 WHERE id=?2 AND purpose='verify_email' AND consumed_at IS NULL";
pub const EMAIL_START_AUDIT: &str = "INSERT INTO iumrah_client_security_audit(id,pilgrim_id,event_type,actor_session_id,created_at) SELECT ?1,?2,'email_verification_started',?3,?4 WHERE EXISTS(SELECT 1 FROM iumrah_client_email_challenges WHERE id=?5 AND id NOT LIKE 'challenge-login-%' AND id NOT LIKE 'challenge-register-%' AND id NOT LIKE 'challenge-activate-%' AND id NOT LIKE 'challenge-recovery-%' AND pilgrim_id=?2 AND purpose='verify_email' AND consumed_at IS NULL)";
pub const SMS_CREATE: &str = "INSERT INTO iumrah_client_sms_challenges(id,purpose,pilgrim_id,phone_normalized,phone_display,code_salt,code_hash,code_iterations,attempts,max_attempts,expires_at,created_at,request_ip_hash) SELECT ?1,'verify_phone',?2,?3,?4,?5,?6,100000,0,5,?7,?8,?9 WHERE EXISTS(SELECT 1 FROM iumrah_account_sessions s JOIN iumrah_client_session_bindings b ON b.token_hash=s.token_hash AND b.pilgrim_id=s.pilgrim_id JOIN iumrah_client_devices d ON d.id=b.device_id AND d.pilgrim_id=s.pilgrim_id JOIN iumrah_client_security_proofs p ON p.session_id=b.session_id AND p.pilgrim_id=s.pilgrim_id WHERE s.pilgrim_id=?2 AND s.token_hash=?10 AND s.revoked_at IS NULL AND s.expires_at>?8 AND d.id=?11 AND d.secret_hash=?12 AND d.revoked_at IS NULL AND p.proof_hash=?13 AND p.purpose='contact_change' AND p.consumed_at IS NULL AND p.expires_at>?8) AND (SELECT COUNT(*) FROM iumrah_client_sms_challenges WHERE purpose='verify_phone' AND created_at>?14 AND (phone_normalized=?3 OR (?9<>'' AND request_ip_hash=?9) OR pilgrim_id=?2))<5 AND NOT EXISTS(SELECT 1 FROM iumrah_client_account_phones WHERE phone_normalized=?3 AND pilgrim_id<>?2) RETURNING id";
pub const SMS_READ: &str = "SELECT id,phone_normalized AS normalized,phone_display AS display,code_salt,code_hash,code_iterations FROM iumrah_client_sms_challenges WHERE id=?1 AND id NOT LIKE 'sms-recovery-%' AND id NOT LIKE 'sms-booking-%' AND pilgrim_id=?2 AND purpose='verify_phone' AND consumed_at IS NULL AND expires_at>?3 AND attempts<max_attempts LIMIT 1";
pub const SMS_BAD: &str = "UPDATE iumrah_client_sms_challenges SET attempts=attempts+1,consumed_at=CASE WHEN attempts+1>=max_attempts THEN ?3 ELSE consumed_at END WHERE id=?1 AND id NOT LIKE 'sms-recovery-%' AND id NOT LIKE 'sms-booking-%' AND pilgrim_id=?2 AND purpose='verify_phone' AND consumed_at IS NULL AND expires_at>?3 AND attempts<max_attempts AND code_hash=?4";
pub const SMS_AUTHORIZE: &str = "INSERT INTO iumrah_client_security_audit(id,pilgrim_id,event_type,actor_session_id,created_at) SELECT ?1,?2,'account_phone_changed',b.session_id,?8 FROM iumrah_client_session_bindings b WHERE b.token_hash=?10 AND b.pilgrim_id=?2 AND EXISTS(SELECT 1 FROM iumrah_account_sessions s JOIN iumrah_client_session_bindings b ON b.token_hash=s.token_hash AND b.pilgrim_id=s.pilgrim_id JOIN iumrah_client_devices d ON d.id=b.device_id AND d.pilgrim_id=s.pilgrim_id JOIN iumrah_client_security_proofs p ON p.session_id=b.session_id AND p.pilgrim_id=s.pilgrim_id WHERE s.pilgrim_id=?2 AND s.token_hash=?10 AND s.revoked_at IS NULL AND s.expires_at>?8 AND d.id=?11 AND d.secret_hash=?12 AND d.revoked_at IS NULL AND p.proof_hash=?13 AND p.purpose='contact_change' AND p.consumed_at IS NULL AND p.expires_at>?8) AND EXISTS(SELECT 1 FROM iumrah_client_sms_challenges WHERE id=?5 AND id NOT LIKE 'sms-recovery-%' AND id NOT LIKE 'sms-booking-%' AND pilgrim_id=?2 AND purpose='verify_phone' AND phone_normalized=?3 AND phone_display=?4 AND code_hash=?6 AND code_salt=?7 AND code_iterations=?9 AND consumed_at IS NULL AND expires_at>?8 AND attempts<max_attempts) AND NOT EXISTS(SELECT 1 FROM iumrah_client_account_phones WHERE phone_normalized=?3 AND pilgrim_id<>?2) RETURNING id";
pub const SMS_LINK: &str = "INSERT INTO iumrah_client_account_phones(pilgrim_id,phone_normalized,phone_display,verified_at,updated_at) SELECT ?1,?2,?3,?4,?4 WHERE EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?5 AND pilgrim_id=?1) ON CONFLICT(pilgrim_id) DO UPDATE SET phone_normalized=excluded.phone_normalized,phone_display=excluded.phone_display,verified_at=excluded.verified_at,updated_at=excluded.updated_at";
pub const SMS_PROFILE: &str = "UPDATE pilgrims SET phone=?2,updated_at=?3 WHERE id=?1 AND EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?4 AND pilgrim_id=?1)";
pub const SMS_CONSUME: &str = "UPDATE iumrah_client_sms_challenges SET consumed_at=?2,provider_status=CASE WHEN id=?4 THEN COALESCE(provider_status,'verified') ELSE provider_status END WHERE pilgrim_id=?1 AND consumed_at IS NULL AND EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?3 AND pilgrim_id=?1)";
pub const SMS_COLLISION: &str = "SELECT pilgrim_id FROM iumrah_client_account_phones WHERE phone_normalized=?1 AND pilgrim_id<>?2 LIMIT 1";
pub const SMS_CANCEL: &str = "UPDATE iumrah_client_sms_challenges SET consumed_at=?1,provider_status='failed' WHERE id=?2 AND purpose='verify_phone' AND consumed_at IS NULL";
pub const SMS_START_AUDIT: &str = "INSERT INTO iumrah_client_security_audit(id,pilgrim_id,event_type,actor_session_id,created_at) SELECT ?1,?2,'account_phone_change_started',?3,?4 WHERE EXISTS(SELECT 1 FROM iumrah_client_sms_challenges WHERE id=?5 AND pilgrim_id=?2 AND purpose='verify_phone' AND consumed_at IS NULL)";
pub const PROOF_READ: &str = "SELECT id FROM iumrah_client_security_proofs WHERE proof_hash=?1 AND pilgrim_id=?2 AND session_id=?3 AND purpose='contact_change' AND consumed_at IS NULL AND expires_at>?4 LIMIT 1";
pub const PROOF_CONSUME: &str = "UPDATE iumrah_client_security_proofs SET consumed_at=?1 WHERE proof_hash=?2 AND pilgrim_id=?3 AND session_id=?4 AND purpose='contact_change' AND consumed_at IS NULL AND EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?5 AND pilgrim_id=?3)";
pub const SMS_DELIVERED: &str = "UPDATE iumrah_client_sms_challenges SET provider_sms_id=?1,provider_request_id=?2,provider_status=?3 WHERE id=?4 AND purpose='verify_phone' AND consumed_at IS NULL";

#[derive(Clone,Copy)]
struct Queries {
    create:&'static str, read:&'static str, bad:&'static str, authorize:&'static str,
    link:&'static str, profile:&'static str, consume:&'static str, collision:&'static str,
    cancel:&'static str, start_audit:&'static str,
}
const EMAIL:Queries=Queries{create:EMAIL_CREATE,read:EMAIL_READ,bad:EMAIL_BAD,authorize:EMAIL_AUTHORIZE,link:EMAIL_LINK,profile:EMAIL_PROFILE,consume:EMAIL_CONSUME,collision:EMAIL_COLLISION,cancel:EMAIL_CANCEL,start_audit:EMAIL_START_AUDIT};
const SMS:Queries=Queries{create:SMS_CREATE,read:SMS_READ,bad:SMS_BAD,authorize:SMS_AUTHORIZE,link:SMS_LINK,profile:SMS_PROFILE,consume:SMS_CONSUME,collision:SMS_COLLISION,cancel:SMS_CANCEL,start_audit:SMS_START_AUDIT};
#[derive(Deserialize)]
struct Challenge {id:String,normalized:String,display:String,code_salt:String,code_hash:String,code_iterations:u32}
fn s(v:&str)->JsValue { JsValue::from_str(v) }
fn n(v:u64)->JsValue { JsValue::from_f64(v as f64) }
fn iso(ms:f64)->Result<String>{js_sys::Date::new(&JsValue::from_f64(ms)).to_iso_string().as_string().ok_or_else(||worker::Error::RustError("clock unavailable".into()))}
fn random()->Result<String>{random_token().ok_or_else(||worker::Error::RustError("entropy unavailable".into()))}
fn err(status:u16,error:&str)->Result<Response>{Ok(Response::from_json(&json!({"ok":false,"error":error}))?.with_status(status))}
pub fn is_path(path:&str)->bool{matches!(path,"/api/package/client/account/email/start"|"/api/package/client/account/email/confirm"|"/api/package/client/account/security/phone/start"|"/api/package/client/account/security/phone/confirm")}
async fn proof_valid(db:&worker::D1Database,proof:&str,pid:&JsValue,session:&str,now:&str)->Result<bool>{
    Ok(db.prepare(PROOF_READ).bind(&[s(proof),pid.clone(),s(session),s(now)])?.first::<Value>(None).await?.is_some())
}
async fn collision(db:&worker::D1Database,q:Queries,normalized:&str,pid:&JsValue)->Result<bool>{
    Ok(db.prepare(q.collision).bind(&[s(normalized),pid.clone()])?.first::<Value>(None).await?.is_some())
}
pub async fn dispatch(mut req:Request,env:&Env)->Result<Response>{
    let path=req.path();let start=path.ends_with("/start");let sms=path.contains("/security/phone/");let q=if sms{SMS}else{EMAIL};
    let already=if sms{"PHONE_ALREADY_CONNECTED"}else{"EMAIL_ALREADY_CONNECTED"};
    let unavailable=if sms{"SMS_DELIVERY_UNAVAILABLE"}else{"EMAIL_DELIVERY_UNAVAILABLE"};
    let unconfigured=if sms{"SMS_DELIVERY_NOT_CONFIGURED"}else{"EMAIL_DELIVERY_NOT_CONFIGURED"};
    if req.method().to_string()!="POST"{let mut r=err(405,"METHOD_NOT_ALLOWED")?;r.headers_mut().set("allow","POST")?;return Ok(r);}
    let fixtures=env.var("KEPLER_IDENTITY_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()==Some("local-fixtures-v1");
    let live=(PRODUCTION_READY||crate::client_runtime::live(env))&&env.var("KEPLER_IDENTITY_PROVIDER_MODE").ok().map(|v|v.to_string()).as_deref()==Some("live-v1");
    if !fixtures&&!live{return err(503,"IDENTITY_PREVIEW_DISABLED");}
    let header=req.headers().get("authorization")?.unwrap_or_default();let Some(token)=bearer(&header)else{return err(401,"ACCOUNT_SESSION_REQUIRED")};let th=sha256_hex(token);
    let storage=Storage::new(env);let now=iso(js_sys::Date::now())?;
    let Some(p)=storage.account(&th,&now).await?else{return err(401,"ACCOUNT_SESSION_INVALID")};let pid=n(p.id);
    let install=req.headers().get("x-iumrah-device-id")?.unwrap_or_default();let secret=req.headers().get("x-iumrah-device-secret")?.unwrap_or_default();
    if install.is_empty()||secret.is_empty(){return err(428,"DEVICE_REGISTRATION_REQUIRED");}
    let Some(auth)=storage.authenticate_device(&th,p.id,&install,&secret,&now).await?else{return err(403,"DEVICE_AUTHENTICATION_FAILED")};
    let raw_proof=clean(&req.headers().get("x-iumrah-security-proof")?.unwrap_or_default(),512);
    let proof=sha256_hex(&raw_proof);let db=storage.hotels()?;
    if raw_proof.is_empty()||!proof_valid(&db,&proof,&pid,&auth.session_id,&now).await?{return err(403,"SECURITY_REAUTH_REQUIRED");}
    if req.headers().get("content-length")?.and_then(|v|v.parse::<usize>().ok()).is_some_and(|v|v>16384){return err(413,"REQUEST_TOO_LARGE");}
    let bytes=req.bytes().await?;if bytes.len()>16384{return err(413,"REQUEST_TOO_LARGE");}
    let body=serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
    let secret_hash=sha256_hex(&secret);
    if start{
        let (normalized,display)=if sms{
            let phone=normalize_phone(body["phone"].as_str().unwrap_or(""));
            if !phone.starts_with("+998"){return err(400,"SMS_COUNTRY_UNSUPPORTED");}
            if !valid_uzbek_phone(&phone){return err(400,"PHONE_INVALID");}
            if collision(&db,q,&phone,&pid).await?{return err(409,already);}
            (phone.clone(),phone)
        }else{
            let display=clean(body["email"].as_str().unwrap_or(""),254);
            let Some(normalized)=normalize_email(&display)else{return err(400,"EMAIL_INVALID")};(normalized,display)
        };
        // Never send real SMS/email or return a generated code in preview.
        if !live||!crate::contact_delivery::configured(env,sms){return err(503,unconfigured);}
        let id=challenge_id(sms).ok_or_else(||worker::Error::RustError("entropy unavailable".into()))?;
        let code=random_otp().ok_or_else(||worker::Error::RustError("entropy unavailable".into()))?;
        let salt=challenge_salt().ok_or_else(||worker::Error::RustError("entropy unavailable".into()))?;let digest=otp_digest(&code,&salt,MAX_PASSWORD_ITERATIONS).ok_or_else(||worker::Error::RustError("OTP digest unavailable".into()))?;
        let ms=js_sys::Date::now();let now=iso(ms)?;let expires=iso(ms+600_000.0)?;let since=iso(ms-3_600_000.0)?;
        let ip=clean(&req.headers().get("cf-connecting-ip")?.unwrap_or_default(),80);let ip_hash=if ip.is_empty(){String::new()}else{sha256_hex(&ip)};
        let args=[s(&id),pid.clone(),s(&normalized),s(&display),s(&salt),s(&digest),s(&expires),s(&now),s(&ip_hash),s(&th),s(&auth.device_id),s(&secret_hash),s(&proof),s(&since)];
        if db.prepare(q.create).bind(&args)?.first::<Value>(None).await?.is_none(){
            if storage.authenticate_device(&th,p.id,&install,&secret,&now).await?.is_none(){return err(403,"DEVICE_AUTHENTICATION_FAILED");}
            if !proof_valid(&db,&proof,&pid,&auth.session_id,&now).await?{return err(403,"SECURITY_REAUTH_REQUIRED");}
            if sms&&collision(&db,q,&normalized,&pid).await?{return err(409,already);}
            return err(429,if sms{"SMS_RATE_LIMITED"}else{"EMAIL_RATE_LIMITED"});
        }
        let delivered=if sms{
            match crate::contact_delivery::sms(env,&normalized,&code).await {
                Ok(Some(d))=>{
                    let sms_id=d.sms_id.as_deref().map(s).unwrap_or(JsValue::NULL);let request_id=d.request_id.as_deref().map(s).unwrap_or(JsValue::NULL);
                    db.prepare(SMS_DELIVERED).bind(&[sms_id,request_id,s(&d.status),s(&id)])?.run().await.is_ok()
                },_=>false
            }
        }else{crate::contact_delivery::email(env,&display,&code,body["locale"].as_str().unwrap_or(""),false).await.unwrap_or(false)};
        if !delivered{db.prepare(q.cancel).bind(&[s(&iso(js_sys::Date::now())?),s(&id)])?.run().await?;return err(503,unavailable);}
        db.prepare(q.start_audit).bind(&[s(&format!("audit-{}",random()?)),pid,s(&auth.session_id),s(&iso(js_sys::Date::now())?),s(&id)])?.run().await?;
        return if sms{Response::from_json(&json!({"ok":true,"challengeID":id,"expiresAt":expires,"phone":normalized}))}else{Response::from_json(&json!({"ok":true,"challengeID":id,"expiresAt":expires}))};
    }
    let id=clean(body["challengeID"].as_str().unwrap_or(""),if sms{120}else{100});let code=clean(body["code"].as_str().unwrap_or(""),12);
    if id.is_empty()||code.len()!=6||!code.bytes().all(|v|v.is_ascii_digit()){return err(400,"VERIFICATION_CODE_INVALID");}
    let now=iso(js_sys::Date::now())?;
    let Some(row)=db.prepare(q.read).bind(&[s(&id),pid.clone(),s(&now)])?.first::<Challenge>(None).await?else{return err(400,"VERIFICATION_CODE_INVALID")};
    let Some(digest)=otp_digest(&code,&row.code_salt,row.code_iterations)else{return err(400,"VERIFICATION_CODE_INVALID")};
    if !secret_eq(&digest,&row.code_hash){db.prepare(q.bad).bind(&[s(&row.id),pid,s(&iso(js_sys::Date::now())?),s(&row.code_hash)])?.run().await?;return err(400,"VERIFICATION_CODE_INVALID");}
    if collision(&db,q,&row.normalized,&pid).await?{return err(409,already);}
    // Recheck proof, current session, OTP contents, ownership, expiry and uniqueness
    // inside the transaction; one audit marker gates every write. No replay race.
    let now=iso(js_sys::Date::now())?;let audit=format!("audit-{}",random()?);
    let args=[s(&audit),pid.clone(),s(&row.normalized),s(&row.display),s(&row.id),s(&row.code_hash),s(&row.code_salt),s(&now),n(row.code_iterations as u64),s(&th),s(&auth.device_id),s(&secret_hash),s(&proof)];
    let link=[pid.clone(),s(&row.normalized),s(&row.display),s(&now),s(&audit)];
    let profile=[pid.clone(),s(&row.display),s(&now),s(&audit)];
    let mut consume=vec![pid.clone(),s(&now),s(&audit)];if sms{consume.push(s(&row.id));}
    let result=db.batch(vec![db.prepare(q.authorize).bind(&args)?,db.prepare(q.link).bind(&link)?,db.prepare(q.profile).bind(&profile)?,db.prepare(q.consume).bind(&consume)?,db.prepare(PROOF_CONSUME).bind(&[s(&now),s(&proof),pid.clone(),s(&auth.session_id),s(&audit)])?]).await?;
    if result.first().ok_or_else(||worker::Error::RustError("missing transaction result".into()))?.results::<Value>()?.len()!=1{
        if storage.authenticate_device(&th,p.id,&install,&secret,&now).await?.is_none(){return err(403,"DEVICE_AUTHENTICATION_FAILED");}
        if !proof_valid(&db,&proof,&pid,&auth.session_id,&now).await?{return err(403,"SECURITY_REAUTH_REQUIRED");}
        if collision(&db,q,&row.normalized,&pid).await?{return err(409,already);}
        return err(400,"VERIFICATION_CODE_INVALID");
    }
    if sms{Response::from_json(&json!({"ok":true,"phone":row.normalized,"verifiedAt":now}))}else{Response::from_json(&json!({"ok":true,"email":row.display,"verifiedAt":now}))}
}
