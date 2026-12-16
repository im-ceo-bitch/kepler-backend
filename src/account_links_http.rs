//! Legacy public card and account unlink routes, isolated fixtures only.
use crate::storage::Storage;
use kepler_identity::{bearer, public_identity_signature, random_token, sha256_hex};
use serde_json::{json, Value};
use wasm_bindgen::JsValue;
use worker::{Env, Request, Response, Result};

// The audit marker and deletion are committed as one D1 batch. Authorization is
// repeated inside the transaction to prevent a revoked/demoted actor racing it.
pub const AUTHORIZE_UNLINK: &str = "INSERT INTO iumrah_client_security_audit(id,pilgrim_id,event_type,actor_session_id,target_session_id,created_at) SELECT ?1,s.pilgrim_id,?2,b.session_id,NULL,?3 FROM iumrah_account_sessions s JOIN iumrah_client_session_bindings b ON b.token_hash=s.token_hash AND b.pilgrim_id=s.pilgrim_id JOIN iumrah_client_devices d ON d.id=b.device_id AND d.pilgrim_id=s.pilgrim_id WHERE s.pilgrim_id=?4 AND s.token_hash=?5 AND s.revoked_at IS NULL AND s.expires_at>?3 AND d.id=?6 AND d.secret_hash=?7 AND d.revoked_at IS NULL AND d.is_primary=1 RETURNING id";
pub const UNLINK_APPLE: &str = "DELETE FROM iumrah_client_apple_links WHERE pilgrim_id=?1 AND EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?2 AND pilgrim_id=?1 AND event_type='apple_unlinked')";
pub const UNLINK_GOOGLE: &str = "DELETE FROM iumrah_client_google_links WHERE pilgrim_id=?1 AND EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?2 AND pilgrim_id=?1 AND event_type='google_unlinked')";
fn s(value: &str) -> JsValue { JsValue::from_str(value) }
fn err(status:u16, code:&str)->Result<Response>{Ok(Response::from_json(&json!({"ok":false,"error":code}))?.with_status(status))}
pub fn is_path(path:&str)->bool{matches!(path,"/api/package/client/account/public-card"|"/api/package/client/account/apple/unlink"|"/api/package/client/account/google/unlink")}
pub async fn dispatch(req:&Request,env:&Env)->Result<Response>{
    let path=req.path();
    let card=path.ends_with("/public-card");
    let expected=if card{"GET"}else{"POST"};
    if req.method().to_string()!=expected{let mut r=err(405,"METHOD_NOT_ALLOWED")?;r.headers_mut().set("allow",expected)?;return Ok(r);}
    if env.var("KEPLER_IDENTITY_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()!=Some("local-fixtures-v1"){return err(503,"IDENTITY_PREVIEW_DISABLED");}
    let header=req.headers().get("authorization")?.unwrap_or_default();
    let Some(token)=bearer(&header)else{return err(401,"ACCOUNT_SESSION_REQUIRED")};
    let hash=sha256_hex(token);
    let now=js_sys::Date::new_0().to_iso_string().as_string().ok_or_else(||worker::Error::RustError("clock unavailable".into()))?;
    let storage=Storage::new(env);
    let Some(p)=storage.account(&hash,&now).await?else{return err(401,"ACCOUNT_SESSION_INVALID")};
    if card{
        let material=env.secret("PACKAGE_QUOTE_SEAL_KEY").or_else(|_|env.secret("IGNAV_API_KEY")).ok().map(|v|v.to_string()).unwrap_or_default();
        let Some(signature)=public_identity_signature(&material,p.id)else{return err(503,"PUBLIC_IDENTITY_NOT_CONFIGURED")};
        let id=format!("{:08}",p.id);
        // The fixture-only endpoint uses the canonical origin; do not advertise a
        // preview as the legacy public resolver (which is not migrated yet).
        return Response::from_json(&json!({"ok":true,"iumrahID":id,"url":format!("https://iumrah.app/id/{id}?v={signature}")}));
    }
    let install=req.headers().get("x-iumrah-device-id")?.unwrap_or_default();
    let secret=req.headers().get("x-iumrah-device-secret")?.unwrap_or_default();
    if install.is_empty()||secret.is_empty(){return err(428,"DEVICE_REGISTRATION_REQUIRED");}
    let Some(auth)=storage.authenticate_device(&hash,p.id,&install,&secret,&now).await?else{return err(403,"DEVICE_AUTHENTICATION_FAILED")};
    if !auth.is_primary{return err(403,"PRIMARY_DEVICE_REQUIRED");}
    let (event,sql)=if path.ends_with("/apple/unlink"){("apple_unlinked",UNLINK_APPLE)}else{("google_unlinked",UNLINK_GOOGLE)};
    let audit=format!("audit-{}",random_token().ok_or_else(||worker::Error::RustError("entropy unavailable".into()))?);
    let db=storage.hotels()?;let pid=JsValue::from_f64(p.id as f64);
    let results=db.batch(vec![db.prepare(AUTHORIZE_UNLINK).bind(&[s(&audit),s(event),s(&now),pid.clone(),s(&hash),s(&auth.device_id),s(&sha256_hex(&secret))])?,db.prepare(sql).bind(&[pid,s(&audit)])?]).await?;
    if results.first().ok_or_else(||worker::Error::RustError("missing transaction result".into()))?.results::<Value>()?.len()!=1{return err(403,"DEVICE_AUTHENTICATION_FAILED");}
    Response::from_json(&json!({"ok":true}))
}
