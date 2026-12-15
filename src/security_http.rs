//! Authenticated device session management. Existing token/device proofs, scoped SQL,
//! no caller-supplied account id. Enabled only in the isolated fixture configuration.
use kepler_identity::{bearer,device_credentials_valid,random_token,secret_eq,sha256_hex};
use serde::Deserialize;
use serde_json::{json,Value};
use wasm_bindgen::JsValue;
use worker::{Env,Request,Response,Result};
use crate::storage::Storage;

pub const SESSION_LIST: &str = "SELECT b.session_id,b.token_hash,s.created_at,s.expires_at,COALESCE(s.last_used_at,b.last_seen_at) AS last_active_at,b.last_city,b.last_region,b.last_country,d.name,d.model,d.platform,d.os_version,d.app_version,d.is_primary FROM iumrah_account_sessions s JOIN iumrah_client_session_bindings b ON b.token_hash=s.token_hash AND b.pilgrim_id=s.pilgrim_id LEFT JOIN iumrah_client_devices d ON d.id=b.device_id AND d.pilgrim_id=s.pilgrim_id AND d.revoked_at IS NULL WHERE s.pilgrim_id=?1 AND s.revoked_at IS NULL AND s.expires_at>?2 ORDER BY CASE WHEN b.token_hash=?3 THEN 0 ELSE 1 END,COALESCE(s.last_used_at,b.last_seen_at) DESC";
pub const PRIMARY: &str = "SELECT id FROM iumrah_client_devices WHERE pilgrim_id=?1 AND is_primary=1 AND revoked_at IS NULL LIMIT 1";
pub const APPLE: &str = "SELECT linked_at FROM iumrah_client_apple_links WHERE pilgrim_id=?1 LIMIT 1";
pub const GOOGLE: &str = "SELECT linked_at FROM iumrah_client_google_links WHERE pilgrim_id=?1 LIMIT 1";
pub const PHONE: &str = "SELECT phone_display,phone_normalized,verified_at FROM iumrah_client_account_phones WHERE pilgrim_id=?1 LIMIT 1";
pub const EMAIL: &str = "SELECT email_display,verified_at FROM iumrah_client_account_emails WHERE pilgrim_id=?1 LIMIT 1";
// Single atomic authorization predicate: target and actor must still belong to the same account,
// the actor's device must still be trusted, and only a primary device may terminate another session.
pub const TERMINATE: &str = "UPDATE iumrah_account_sessions SET revoked_at=?1 WHERE revoked_at IS NULL AND expires_at>?1 AND pilgrim_id=?2 AND token_hash=(SELECT b.token_hash FROM iumrah_client_session_bindings b WHERE b.session_id=?3 AND b.pilgrim_id=?2) AND EXISTS(SELECT 1 FROM iumrah_account_sessions a JOIN iumrah_client_session_bindings b ON b.token_hash=a.token_hash AND b.pilgrim_id=a.pilgrim_id JOIN iumrah_client_devices d ON d.id=b.device_id AND d.pilgrim_id=b.pilgrim_id WHERE a.token_hash=?4 AND a.pilgrim_id=?2 AND a.revoked_at IS NULL AND a.expires_at>?1 AND d.id=?5 AND d.revoked_at IS NULL AND d.secret_hash=?6 AND (a.token_hash=iumrah_account_sessions.token_hash OR d.is_primary=1)) RETURNING token_hash";
pub const TARGET: &str = "SELECT b.token_hash FROM iumrah_client_session_bindings b JOIN iumrah_account_sessions s ON b.token_hash=s.token_hash AND b.pilgrim_id=s.pilgrim_id WHERE b.session_id=?1 AND b.pilgrim_id=?2 AND s.revoked_at IS NULL AND s.expires_at>?3 LIMIT 1";
// Audit must correspond to the successful UPDATE in the same D1 batch (SQLite changes()).
pub const AUDIT_IF_CHANGED: &str = "INSERT INTO iumrah_client_security_audit(id,pilgrim_id,event_type,actor_session_id,target_session_id,created_at) SELECT ?1,?2,'session_terminated',?3,?4,?5 WHERE changes()=1";
#[derive(Deserialize)]struct Target {token_hash:String}
fn response(status:u16,body:Value)->Result<Response>{Ok(Response::from_json(&body)?.with_status(status))}
fn err(status:u16,error:&str)->Result<Response>{response(status,json!({"ok":false,"error":error}))}
fn s(v:&str)->JsValue{JsValue::from_str(v)}
pub fn is_path(path:&str)->bool{path=="/api/package/client/account/security"||path.strip_prefix("/api/package/client/account/security/sessions/").is_some_and(|v|!v.is_empty()&&!v.contains('/'))}
fn string(v:&Value,key:&str)->String{v[key].as_str().unwrap_or("").to_owned()}
fn preferred(v:&Value,key:&str,fallback:&str)->String{let s=string(v,key);if s.is_empty(){fallback.to_owned()}else{s}}
pub async fn dispatch(req:&Request,env:&Env)->Result<Response>{dispatch_inner(req,env,false).await}
pub async fn overview_after_mutation(req:&Request,env:&Env)->Result<Response>{dispatch_inner(req,env,true).await}
async fn dispatch_inner(req:&Request,env:&Env,overview_only:bool)->Result<Response>{
    let path=req.path();let target=if overview_only{None}else{path.strip_prefix("/api/package/client/account/security/sessions/")};let expected=if target.is_some(){"DELETE"}else{"GET"};
    if !overview_only && req.method().to_string()!=expected{let mut r=err(405,"METHOD_NOT_ALLOWED")?;r.headers_mut().set("allow",expected)?;return Ok(r);}
    if env.var("KEPLER_IDENTITY_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()!=Some("local-fixtures-v1"){return err(503,"IDENTITY_PREVIEW_DISABLED");}
    let header=req.headers().get("authorization")?.unwrap_or_default();let Some(token)=bearer(&header) else{return err(401,"ACCOUNT_SESSION_REQUIRED")};let hash=sha256_hex(token);
    let now=js_sys::Date::new_0().to_iso_string().as_string().ok_or_else(||worker::Error::RustError("clock unavailable".into()))?;
    let storage=Storage::new(env);let Some(p)=storage.account(&hash,&now).await? else{return err(401,"ACCOUNT_SESSION_INVALID")};
    let install=req.headers().get("x-iumrah-device-id")?.unwrap_or_default();let secret=req.headers().get("x-iumrah-device-secret")?.unwrap_or_default();
    if install.is_empty()||secret.is_empty(){return err(428,"DEVICE_REGISTRATION_REQUIRED");}
    if !device_credentials_valid(&install,&secret){return err(403,"DEVICE_AUTHENTICATION_FAILED");}
    let Some(auth)=storage.authenticate_device(&hash,p.id,&install,&secret,&now).await? else{return err(403,"DEVICE_AUTHENTICATION_FAILED")};
    let db=storage.hotels()?;let pid=JsValue::from_f64(p.id as f64);
    if let Some(target)=target{
        // IDs generated by old and new servers are opaque ASCII URL-safe strings.
        if target.len()>160||!target.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-'||b==b'_'){return err(404,"SESSION_NOT_FOUND");}
        let Some(row)=db.prepare(TARGET).bind(&[s(target),pid.clone(),s(&now)])?.first::<Target>(None).await? else{return err(404,"SESSION_NOT_FOUND")};
        let own=secret_eq(&row.token_hash,&hash);if !own&&!auth.is_primary{return err(403,"PRIMARY_DEVICE_REQUIRED");}
        let audit_id=format!("audit-{}",random_token().ok_or_else(||worker::Error::RustError("entropy unavailable".into()))?);
        let result=db.batch(vec![db.prepare(TERMINATE).bind(&[s(&now),pid.clone(),s(target),s(&hash),s(&auth.device_id),s(&sha256_hex(&secret))])?,db.prepare(AUDIT_IF_CHANGED).bind(&[s(&audit_id),pid,s(&auth.session_id),s(target),s(&now)])?]).await?;
        let changed=result.first().ok_or_else(||worker::Error::RustError("missing transaction result".into()))?.results::<Target>()?;
        if changed.len()!=1{return err(403,"DEVICE_AUTHENTICATION_FAILED");}
        return response(200,json!({"ok":true,"signedOut":own}));
    }
    let rows=db.prepare(SESSION_LIST).bind(&[pid.clone(),s(&now),s(&hash)])?.all().await?.results::<Value>()?;
    let sessions:Vec<_>=rows.iter().map(|row|{let current=row["token_hash"].as_str()==Some(hash.as_str());json!({"id":row["session_id"],"deviceName":preferred(row,"name","Unknown device"),"model":string(row,"model"),"platform":string(row,"platform"),"osVersion":string(row,"os_version"),"appVersion":string(row,"app_version"),"city":string(row,"last_city"),"region":string(row,"last_region"),"country":string(row,"last_country"),"createdAt":row["created_at"],"lastActiveAt":row["last_active_at"],"expiresAt":row["expires_at"],"isCurrent":current,"isPrimary":row["is_primary"].as_i64()==Some(1),"canTerminate":current||auth.is_primary})}).collect();
    let primary=db.prepare(PRIMARY).bind(&[pid.clone()])?.first::<Value>(None).await?.is_some();
    let apple=db.prepare(APPLE).bind(&[pid.clone()])?.first::<Value>(None).await?;
    let google=db.prepare(GOOGLE).bind(&[pid.clone()])?.first::<Value>(None).await?;
    let phone=db.prepare(PHONE).bind(&[pid.clone()])?.first::<Value>(None).await?;
    let email=db.prepare(EMAIL).bind(&[pid])?.first::<Value>(None).await?;
    // Check device authorization again after the reads (never expose a revoked session list).
    if storage.authenticate_device(&hash,p.id,&install,&secret,&now).await?.is_none(){return err(403,"DEVICE_AUTHENTICATION_FAILED");}
    response(200,json!({"ok":true,"iumrahID":format!("{:08}",p.id),"currentSessionID":auth.session_id,"currentDeviceIsPrimary":auth.is_primary,"primaryDeviceProtected":primary,"loginPhone":phone.map(|v|json!({"phone":preferred(&v,"phone_display",&string(&v,"phone_normalized")),"verifiedAt":v["verified_at"]})),"loginEmail":email.map(|v|json!({"email":v["email_display"],"verifiedAt":v["verified_at"]})),"apple":{"linked":apple.is_some(),"linkedAt":apple.as_ref().map(|v|&v["linked_at"])},"google":{"linked":google.is_some(),"linkedAt":google.as_ref().map(|v|&v["linked_at"])},"sessions":sessions}))
}
