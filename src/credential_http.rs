//! Password changes and recent-auth proofs. Fixture-only until full migration.
use crate::{login,storage::Storage};
use kepler_identity::{bearer,legacy_password_digest,random_token,secret_eq,sha256_hex,MAX_PASSWORD_ITERATIONS};
use serde::Deserialize;
use serde_json::{json,Value};
use wasm_bindgen::JsValue;
use worker::{Env,Request,Response,Result};
// A transaction-specific audit marker binds every subsequent mutation to the
// authenticated session and credential version at the instant of the transaction.
pub const AUTHORIZE: &str = "INSERT INTO iumrah_client_security_audit(id,pilgrim_id,event_type,actor_session_id,target_session_id,created_at) SELECT ?1,a.pilgrim_id,?2,b.session_id,b.session_id,?3 FROM iumrah_accounts a JOIN iumrah_account_sessions s ON s.pilgrim_id=a.pilgrim_id JOIN iumrah_client_session_bindings b ON b.token_hash=s.token_hash AND b.pilgrim_id=a.pilgrim_id JOIN iumrah_client_devices d ON d.id=b.device_id AND d.pilgrim_id=a.pilgrim_id WHERE a.pilgrim_id=?4 AND a.password_hash=?5 AND a.password_salt=?6 AND a.password_iterations=?7 AND (a.locked_until IS NULL OR a.locked_until<=?3) AND s.token_hash=?8 AND s.revoked_at IS NULL AND s.expires_at>?3 AND d.id=?9 AND d.secret_hash=?10 AND d.revoked_at IS NULL RETURNING id";
pub const CHANGE: &str = "UPDATE iumrah_accounts SET password_salt=?1,password_hash=?2,password_iterations=?3,password_updated_at=?4,failed_attempts=0,locked_until=NULL WHERE pilgrim_id=?5 AND EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?6 AND pilgrim_id=?5)";
pub const REVOKE_OTHERS: &str = "UPDATE iumrah_account_sessions SET revoked_at=?1 WHERE pilgrim_id=?2 AND token_hash<>?3 AND revoked_at IS NULL AND EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?4 AND pilgrim_id=?2)";
pub const REVOKE_PROOFS: &str = "UPDATE iumrah_client_security_proofs SET consumed_at=?1 WHERE pilgrim_id=?2 AND consumed_at IS NULL AND EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?3 AND pilgrim_id=?2)";
pub const CLEAR_FAILURES: &str = "UPDATE iumrah_accounts SET failed_attempts=0,locked_until=NULL WHERE pilgrim_id=?1 AND EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?2 AND pilgrim_id=?1)";
pub const DEMOTE: &str = "UPDATE iumrah_client_devices SET is_primary=0 WHERE pilgrim_id=?1 AND id<>?2 AND revoked_at IS NULL AND EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?3 AND pilgrim_id=?1)";
pub const PROMOTE: &str = "UPDATE iumrah_client_devices SET is_primary=1 WHERE pilgrim_id=?1 AND id=?2 AND revoked_at IS NULL AND EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?3 AND pilgrim_id=?1)";
pub const OLD_PROOF: &str = "UPDATE iumrah_client_security_proofs SET consumed_at=?1 WHERE pilgrim_id=?2 AND session_id=?3 AND purpose='contact_change' AND consumed_at IS NULL AND EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?4 AND pilgrim_id=?2)";
pub const ISSUE_PROOF: &str = "INSERT INTO iumrah_client_security_proofs(id,proof_hash,pilgrim_id,session_id,purpose,created_at,expires_at) SELECT ?1,?2,?3,?4,'contact_change',?5,?6 WHERE EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?7 AND pilgrim_id=?3)";
#[derive(Deserialize)]struct Credential{password_salt:String,password_hash:String,password_iterations:u32,locked_until:Option<String>}
#[derive(Deserialize)]struct Lock{locked_until:Option<String>}
fn s(v:&str)->JsValue{JsValue::from_str(v)}
fn random()->Result<String>{random_token().ok_or_else(||worker::Error::RustError("entropy unavailable".into()))}
fn iso(ms:f64)->Result<String>{js_sys::Date::new(&JsValue::from_f64(ms)).to_iso_string().as_string().ok_or_else(||worker::Error::RustError("clock unavailable".into()))}
fn err(status:u16,error:&str)->Result<Response>{Ok(Response::from_json(&json!({"ok":false,"error":error}))?.with_status(status))}
pub fn is_path(path:&str)->bool{matches!(path,"/api/package/client/account/security/password/change"|"/api/package/client/account/security/claim-primary"|"/api/package/client/account/security/authorize/password")}
pub async fn dispatch(mut req:Request,env:&Env)->Result<Response>{
 let path=req.path();let change=path.ends_with("/password/change");let proof=path.ends_with("/authorize/password");
 if req.method().to_string()!="POST"{let mut r=err(405,"METHOD_NOT_ALLOWED")?;r.headers_mut().set("allow","POST")?;return Ok(r);}
 if env.var("KEPLER_IDENTITY_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()!=Some("local-fixtures-v1"){return err(503,"IDENTITY_PREVIEW_DISABLED");}
 let header=req.headers().get("authorization")?.unwrap_or_default();let Some(token)=bearer(&header)else{return err(401,"ACCOUNT_SESSION_REQUIRED")};let th=sha256_hex(token);
 let ms=js_sys::Date::now();let now=iso(ms)?;let storage=Storage::new(env);
 let Some(p)=storage.account(&th,&now).await?else{return err(401,"ACCOUNT_SESSION_INVALID")};
 let install=req.headers().get("x-iumrah-device-id")?.unwrap_or_default();let secret=req.headers().get("x-iumrah-device-secret")?.unwrap_or_default();
 if install.is_empty()||secret.is_empty(){return err(428,"DEVICE_REGISTRATION_REQUIRED");}
 let Some(auth)=storage.authenticate_device(&th,p.id,&install,&secret,&now).await?else{return err(403,"DEVICE_AUTHENTICATION_FAILED")};
 if req.headers().get("content-length")?.and_then(|v|v.parse::<usize>().ok()).is_some_and(|n|n>16384){return err(413,"REQUEST_TOO_LARGE");}
 let bytes=req.bytes().await?;if bytes.len()>16384{return err(413,"REQUEST_TOO_LARGE");}
 let Ok(body)=serde_json::from_slice::<Value>(&bytes)else{return err(400,"INVALID_JSON")};
 let password=body[if change{"currentPassword"}else{"password"}].as_str().unwrap_or("");let new=body["newPassword"].as_str().unwrap_or("");
 if change&&!(8..=128).contains(&new.encode_utf16().count()){return err(400,"PASSWORD_TOO_WEAK");}
 if !(8..=128).contains(&password.encode_utf16().count()){return err(401,"INVALID_CREDENTIALS");}
 let pid=JsValue::from_f64(p.id as f64);let db=storage.hotels()?;
 let Some(c)=db.prepare(login::CREDENTIAL).bind(&[pid.clone()])?.first::<Credential>(None).await?else{return err(401,"INVALID_CREDENTIALS")};
 if c.locked_until.as_deref().is_some_and(|v|v>now.as_str()){return err(423,"ACCOUNT_TEMPORARILY_LOCKED");}
 let Some(expected)=legacy_password_digest(password,&c.password_salt,c.password_iterations)else{return err(409,"UNSUPPORTED_PASSWORD_ITERATIONS")};let it=JsValue::from_f64(f64::from(c.password_iterations));
 if !secret_eq(&expected,&c.password_hash){let lock=iso(ms+900_000.0)?;let row=db.prepare(login::FAILED).bind(&[s(&lock),pid,s(&c.password_hash),s(&c.password_salt),it,s(&now)])?.first::<Lock>(None).await?;return if row.and_then(|r|r.locked_until).is_some(){err(423,"ACCOUNT_TEMPORARILY_LOCKED")}else{err(401,"INVALID_CREDENTIALS")};}
 let audit=format!("audit-{}",random()?);let event=if change{"password_changed"}else if proof{"contact_change_authorized_password"}else{"primary_device_claimed"};
 let mut batch=vec![db.prepare(AUTHORIZE).bind(&[s(&audit),s(event),s(&now),pid.clone(),s(&c.password_hash),s(&c.password_salt),it,s(&th),s(&auth.device_id),s(&sha256_hex(&secret))])?];
 let mut proof_response=None;
 if change{let salt=random()?;let hash=legacy_password_digest(new,&salt,MAX_PASSWORD_ITERATIONS).ok_or_else(||worker::Error::RustError("password digest unavailable".into()))?;
  batch.push(db.prepare(CHANGE).bind(&[s(&salt),s(&hash),JsValue::from_f64(f64::from(MAX_PASSWORD_ITERATIONS)),s(&now),pid.clone(),s(&audit)])?);
  batch.push(db.prepare(REVOKE_OTHERS).bind(&[s(&now),pid.clone(),s(&th),s(&audit)])?);batch.push(db.prepare(REVOKE_PROOFS).bind(&[s(&now),pid,s(&audit)])?);
 }else{batch.push(db.prepare(CLEAR_FAILURES).bind(&[pid.clone(),s(&audit)])?);batch.push(db.prepare(DEMOTE).bind(&[pid.clone(),s(&auth.device_id),s(&audit)])?);batch.push(db.prepare(PROMOTE).bind(&[pid.clone(),s(&auth.device_id),s(&audit)])?);
  if proof{let raw=random()?;let id=format!("proof-{}",random()?);let expires=iso(ms+600_000.0)?;batch.push(db.prepare(OLD_PROOF).bind(&[s(&now),pid.clone(),s(&auth.session_id),s(&audit)])?);batch.push(db.prepare(ISSUE_PROOF).bind(&[s(&id),s(&sha256_hex(&raw)),pid,s(&auth.session_id),s(&now),s(&expires),s(&audit)])?);proof_response=Some((raw,expires));}
 }
 let results=db.batch(batch).await?;if results.first().ok_or_else(||worker::Error::RustError("missing transaction result".into()))?.results::<Value>()?.len()!=1{return err(403,"DEVICE_AUTHENTICATION_FAILED");}
 if change{return Response::from_json(&json!({"ok":true,"sessionsRevoked":true}));}
 let mut overview=crate::security_http::overview_after_mutation(&req,env).await?;if overview.status_code()!=200{return Ok(overview);}
 if let Some((raw,expires))=proof_response{let value:Value=overview.json().await?;Response::from_json(&json!({"ok":true,"securityProof":raw,"proofExpiresAt":expires,"overview":value}))}else{Ok(overview)}
}
