//! Password login using the existing schema. Native scope is independently gated. All successful writes
//! are in one D1 transaction and conditional on the verified credential version.
use kepler_identity::{login_identifier,random_token,secret_eq,sha256_hex,LoginDevice,LoginIdentifier,Pilgrim};
use serde::Deserialize;
use serde_json::{json,Value};
use wasm_bindgen::JsValue;
use worker::{Env,Request,Response,Result};

pub const EMAIL_ID: &str = "SELECT pilgrim_id FROM iumrah_client_account_emails WHERE email_normalized=?1 AND verified_at IS NOT NULL LIMIT 1";
pub const CREDENTIAL: &str = "SELECT a.password_salt,a.password_hash,a.password_iterations,a.locked_until FROM iumrah_accounts a JOIN pilgrims p ON p.id=a.pilgrim_id WHERE a.pilgrim_id=?1 LIMIT 1";
pub const FAILED: &str = "UPDATE iumrah_accounts SET failed_attempts=CASE WHEN failed_attempts>=5 THEN 0 ELSE failed_attempts+1 END,locked_until=CASE WHEN failed_attempts>=5 THEN ?1 ELSE NULL END WHERE pilgrim_id=?2 AND password_hash=?3 AND password_salt=?4 AND password_iterations=?5 AND (locked_until IS NULL OR locked_until<=?6) RETURNING locked_until";
pub const DEVICE: &str = "SELECT secret_hash FROM iumrah_client_devices WHERE pilgrim_id=?1 AND installation_id=?2 LIMIT 1";
pub const ISSUE: &str = "INSERT INTO iumrah_account_sessions(token_hash,pilgrim_id,created_at,expires_at,last_used_at) SELECT ?1,a.pilgrim_id,?2,?3,?2 FROM iumrah_accounts a JOIN pilgrims p ON p.id=a.pilgrim_id WHERE a.pilgrim_id=?4 AND a.password_hash=?5 AND a.password_salt=?6 AND a.password_iterations=?7 AND (a.locked_until IS NULL OR a.locked_until<=?2) AND NOT EXISTS(SELECT 1 FROM iumrah_client_devices d WHERE d.pilgrim_id=a.pilgrim_id AND d.installation_id=?8 AND d.secret_hash<>?9)";
pub const NATIVE_EMAIL_ISSUE: &str = "INSERT INTO iumrah_account_sessions(token_hash,pilgrim_id,created_at,expires_at,last_used_at) SELECT ?1,a.pilgrim_id,?2,?3,?2 FROM iumrah_accounts a JOIN pilgrims p ON p.id=a.pilgrim_id WHERE a.pilgrim_id=?4 AND a.password_hash=?5 AND a.password_salt=?6 AND a.password_iterations=?7 AND (a.locked_until IS NULL OR a.locked_until<=?2) AND NOT EXISTS(SELECT 1 FROM iumrah_client_devices d WHERE d.pilgrim_id=a.pilgrim_id AND d.installation_id=?8 AND d.secret_hash<>?9) AND EXISTS(SELECT 1 FROM iumrah_client_account_emails e WHERE e.pilgrim_id=a.pilgrim_id AND e.email_normalized=?10 AND e.verified_at IS NOT NULL AND length(trim(e.verified_at))>0)";
pub const UPSERT_DEVICE: &str = "INSERT INTO iumrah_client_devices(id,pilgrim_id,installation_id,secret_hash,name,model,platform,os_version,app_version,locale,created_at,first_seen_at,last_seen_at) SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?11,?11 WHERE EXISTS(SELECT 1 FROM iumrah_account_sessions WHERE token_hash=?12 AND pilgrim_id=?2) ON CONFLICT(pilgrim_id,installation_id) DO UPDATE SET name=excluded.name,model=excluded.model,platform=excluded.platform,os_version=excluded.os_version,app_version=excluded.app_version,locale=excluded.locale,last_seen_at=excluded.last_seen_at,revoked_at=NULL WHERE iumrah_client_devices.secret_hash=excluded.secret_hash";
pub const RETIRE: &str = "UPDATE iumrah_account_sessions SET revoked_at=?1 WHERE pilgrim_id=?2 AND token_hash<>?3 AND revoked_at IS NULL AND token_hash IN(SELECT b.token_hash FROM iumrah_client_session_bindings b JOIN iumrah_client_devices d ON d.id=b.device_id AND d.pilgrim_id=b.pilgrim_id WHERE b.pilgrim_id=?2 AND d.installation_id=?4) AND EXISTS(SELECT 1 FROM iumrah_account_sessions WHERE token_hash=?3 AND pilgrim_id=?2)";
pub const ROTATE: &str = "UPDATE iumrah_client_session_bindings SET token_hash=?1,last_seen_at=?2 WHERE session_id=(SELECT b.session_id FROM iumrah_client_session_bindings b JOIN iumrah_client_devices d ON d.id=b.device_id AND d.pilgrim_id=b.pilgrim_id WHERE b.pilgrim_id=?3 AND d.installation_id=?4 ORDER BY b.last_seen_at DESC,b.session_id LIMIT 1) AND EXISTS(SELECT 1 FROM iumrah_account_sessions WHERE token_hash=?1 AND pilgrim_id=?3)";
pub const BIND: &str = "INSERT INTO iumrah_client_session_bindings(session_id,token_hash,pilgrim_id,device_id,created_at,last_seen_at) SELECT ?1,?2,?3,d.id,?4,?4 FROM iumrah_client_devices d JOIN iumrah_account_sessions s ON s.pilgrim_id=d.pilgrim_id WHERE d.pilgrim_id=?3 AND d.installation_id=?5 AND d.secret_hash=?6 AND d.revoked_at IS NULL AND s.token_hash=?2 AND NOT EXISTS(SELECT 1 FROM iumrah_client_session_bindings WHERE token_hash=?2)";
pub const SUCCESS: &str = "UPDATE iumrah_accounts SET failed_attempts=0,locked_until=NULL,last_login_at=?1 WHERE pilgrim_id=?2 AND EXISTS(SELECT 1 FROM iumrah_client_session_bindings WHERE token_hash=?3 AND pilgrim_id=?2)";
pub const AUDIT: &str = "INSERT INTO iumrah_client_security_audit(id,pilgrim_id,event_type,actor_session_id,target_session_id,created_at) SELECT ?1,pilgrim_id,'password_sign_in',session_id,session_id,?2 FROM iumrah_client_session_bindings WHERE token_hash=?3 AND pilgrim_id=?4";
pub const FINISH: &str = "SELECT p.id,p.first_name,p.last_name,p.display_name,p.phone,p.email,p.telegram,p.whatsapp FROM pilgrims p JOIN iumrah_account_sessions s ON p.id=s.pilgrim_id JOIN iumrah_client_session_bindings b ON b.token_hash=s.token_hash AND b.pilgrim_id=p.id JOIN iumrah_client_devices d ON d.id=b.device_id AND d.pilgrim_id=p.id WHERE s.token_hash=?1 AND p.id=?2 AND d.installation_id=?3 AND d.secret_hash=?4 AND s.revoked_at IS NULL AND d.revoked_at IS NULL LIMIT 1";
#[derive(Deserialize)] struct Id {pilgrim_id:u64}
#[derive(Deserialize)] struct Credential {password_salt:String,password_hash:String,password_iterations:u32,locked_until:Option<String>}
#[derive(Deserialize)] struct Lock {locked_until:Option<String>}
#[derive(Deserialize)] struct Device {secret_hash:String}
fn err(status:u16,error:&str)->Result<Response>{Ok(Response::from_json(&json!({"ok":false,"error":error}))?.with_status(status))}
fn iso(ms:f64)->Result<String>{js_sys::Date::new(&JsValue::from_f64(ms)).to_iso_string().as_string().ok_or_else(||worker::Error::RustError("clock unavailable".into()))}
fn s(v:&str)->JsValue{JsValue::from_str(v)}
fn random()->Result<String>{random_token().ok_or_else(||worker::Error::RustError("entropy unavailable".into()))}

pub async fn login(mut req:Request,env:&Env)->Result<Response>{
    if req.method().to_string()!="POST" {let mut r=err(405,"METHOD_NOT_ALLOWED")?;r.headers_mut().set("allow","POST")?;return Ok(r);}
    let native=crate::native_business_release::active(env);
    if !native && env.var("KEPLER_IDENTITY_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()!=Some("local-fixtures-v1"){return err(503,"IDENTITY_PREVIEW_DISABLED");}
    if native && !crate::native_business_release::origin_allowed(&req)?{return err(403,"ORIGIN_NOT_ALLOWED");}
    // Bounded request; native admission is checked before WebCrypto.
    if req.headers().get("content-length")?.and_then(|s|s.parse::<usize>().ok()).is_some_and(|n|n>16384){return err(413,"REQUEST_TOO_LARGE");}
    let bytes=req.bytes().await?;if bytes.len()>16384{return err(413,"REQUEST_TOO_LARGE");}
    let Ok(body)=serde_json::from_slice::<Value>(&bytes) else{return err(401,"INVALID_CREDENTIALS")};
    let ident=body.get("identifier").filter(|v|!v.is_null()).or_else(||body.get("iumrahID")).and_then(Value::as_str).and_then(login_identifier);
    let password=body["password"].as_str().unwrap_or("");
    if !(8..=128).contains(&password.encode_utf16().count()){return err(401,"INVALID_CREDENTIALS");}
    let db=env.d1("HOTELS_DB")?;
    if native && !crate::native_business_release::admit(&db,&req,"password-login",body.get("identifier").filter(|v|!v.is_null()).or_else(||body.get("iumrahID")).and_then(Value::as_str).unwrap_or("")).await?{return err(429,"RATE_LIMITED");}
    let email_login=match &ident{Some(LoginIdentifier::Email(v))=>Some(v.clone()),_=>None};
    if req.path().starts_with("/api/business/v1/auth/") && email_login.is_none(){return err(401,"INVALID_CREDENTIALS");}
    let id=match ident {Some(LoginIdentifier::Id(n))=>n,Some(LoginIdentifier::Email(email))=>db.prepare(EMAIL_ID).bind(&[s(&email)])?.first::<Id>(None).await?.map_or(0,|r|r.pilgrim_id),None=>0};
    if id==0||id>9_007_199_254_740_991{return err(401,"INVALID_CREDENTIALS");}
    let pid=JsValue::from_f64(id as f64);
    let Some(c)=db.prepare(CREDENTIAL).bind(&[pid.clone()])?.first::<Credential>(None).await? else{return err(401,"INVALID_CREDENTIALS")};
    let ms=js_sys::Date::now();let now=iso(ms)?;
    if c.locked_until.as_deref().is_some_and(|t|t>now.as_str()){return err(423,"ACCOUNT_TEMPORARILY_LOCKED");}
    let Some(hash)=crate::native_business_release::password(env,password,&c.password_salt,c.password_iterations).await else{return err(409,"UNSUPPORTED_PASSWORD_ITERATIONS")};
    let iterations=JsValue::from_f64(f64::from(c.password_iterations));
    if !secret_eq(&hash,&c.password_hash){
        let lock=iso(ms+900_000.0)?;
        let row=db.prepare(FAILED).bind(&[s(&lock),pid,s(&c.password_hash),s(&c.password_salt),iterations,s(&now)])?.first::<Lock>(None).await?;
        return if row.and_then(|r|r.locked_until).is_some(){err(423,"ACCOUNT_TEMPORARILY_LOCKED")}else{err(401,"INVALID_CREDENTIALS")};
    }
    let Some(d)=serde_json::from_value::<LoginDevice>(body["device"].clone()).ok().and_then(LoginDevice::normalize) else{return err(400,"INVALID_DEVICE_CREDENTIALS")};
    let dh=sha256_hex(&d.secret);let existing=db.prepare(DEVICE).bind(&[pid.clone(),s(&d.installation_id)])?.first::<Device>(None).await?;
    if existing.is_some_and(|r|!secret_eq(&r.secret_hash,&dh)){return err(403,"DEVICE_ID_CONFLICT");}
    let token=random()?;let th=sha256_hex(&token);let exp=iso(ms+90.0*86_400_000.0)?;
    let device_id=format!("device-{}",random()?);let session_id=format!("session-{}",random()?);let audit_id=format!("audit-{}",random()?);
    let issue=if native {
        if let Some(email)=email_login.as_ref(){
            db.prepare(NATIVE_EMAIL_ISSUE).bind(&[s(&th),s(&now),s(&exp),pid.clone(),s(&c.password_hash),s(&c.password_salt),iterations.clone(),s(&d.installation_id),s(&dh),s(email)])?
        }else{db.prepare(ISSUE).bind(&[s(&th),s(&now),s(&exp),pid.clone(),s(&c.password_hash),s(&c.password_salt),iterations.clone(),s(&d.installation_id),s(&dh)])?}
    }else{db.prepare(ISSUE).bind(&[s(&th),s(&now),s(&exp),pid.clone(),s(&c.password_hash),s(&c.password_salt),iterations,s(&d.installation_id),s(&dh)])?};
    let stmts=vec![
        issue,
        db.prepare(UPSERT_DEVICE).bind(&[s(&device_id),pid.clone(),s(&d.installation_id),s(&dh),s(&d.name),s(&d.model),s(&d.platform),s(&d.os_version),s(&d.app_version),s(&d.locale),s(&now),s(&th)])?,
        db.prepare(RETIRE).bind(&[s(&now),pid.clone(),s(&th),s(&d.installation_id)])?,
        db.prepare(ROTATE).bind(&[s(&th),s(&now),pid.clone(),s(&d.installation_id)])?,
        db.prepare(BIND).bind(&[s(&session_id),s(&th),pid.clone(),s(&now),s(&d.installation_id),s(&dh)])?,
        db.prepare(SUCCESS).bind(&[s(&now),pid.clone(),s(&th)])?,
        db.prepare(AUDIT).bind(&[s(&audit_id),s(&now),s(&th),pid.clone()])?,
        db.prepare(FINISH).bind(&[s(&th),pid,s(&d.installation_id),s(&dh)])?,
    ];
    let result=db.batch(stmts).await?;
    let profile=result.last().ok_or_else(||worker::Error::RustError("batch result unavailable".into()))?.results::<Pilgrim>()?.into_iter().next();
    let Some(profile)=profile else{return err(401,"INVALID_CREDENTIALS")};
    let mut account=profile.profile(false);
    if native{if let Some(email)=email_login{account.email=email;}}
    Response::from_json(&json!({"ok":true,"account":account,"session":{"token":token,"expiresAt":exp}}))
}
