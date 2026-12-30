//! Account removal with durable post-commit cleanup for R2.
use crate::storage::Storage;
use kepler_identity::{bearer,sha256_hex};
use serde_json::{json,Value};
use wasm_bindgen::JsValue;
use worker::{Env,Request,Response,Result};

pub const HAS_TRIPS: &str = "SELECT booking_id FROM pilgrim_trips WHERE pilgrim_id=?1 LIMIT 1";
pub const TABLES: &str = "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name";
pub const SECURITY: &str = "SELECT id FROM iumrah_security_submissions WHERE pilgrim_id=?1 LIMIT 1";
pub const ATTACHMENTS: &str = "SELECT object_key FROM business_chat_attachments WHERE booking_id IN (?1,?2)";
fn s(v:&str)->JsValue{JsValue::from_str(v)}
fn n(v:u64)->JsValue{JsValue::from_f64(v as f64)}
fn err(status:u16,code:&str)->Result<Response>{Ok(Response::from_json(&json!({"ok":false,"error":code}))?.with_status(status))}
fn now()->Result<String>{js_sys::Date::new_0().to_iso_string().as_string().ok_or_else(||worker::Error::RustError("clock unavailable".into()))}
fn identifier(v:&str)->bool{let mut b=v.bytes();b.next().is_some_and(|c|c.is_ascii_alphabetic()||c==b'_')&&b.all(|c|c.is_ascii_alphanumeric()||c==b'_')}
fn financial(v:&str)->bool{["friends","referral","ledger","payment"].iter().any(|p|v.contains(*p))}
fn identity(v:&str)->bool{["iumrah_client_","iumrah_account","iumrah_security_","iumrah_identity_"].iter().any(|p|v.starts_with(*p))||v=="client_notification_devices"}
/// Revalidate all retention conditions inside the same D1 batch. Include the
/// original pilgrim_id as well as the actual canonical referral role columns,
/// which are not all called pilgrim_id in the source schema.
fn guard(financial_checks:&[String])->String{
 let mut conditions=vec!["NOT EXISTS(SELECT 1 FROM pilgrim_trips WHERE pilgrim_id=?1)".to_owned(),"NOT EXISTS(SELECT 1 FROM iumrah_security_submissions WHERE pilgrim_id=?1)".to_owned(),"EXISTS(SELECT 1 FROM iumrah_account_sessions WHERE pilgrim_id=?1 AND token_hash=?2 AND revoked_at IS NULL AND expires_at>?3)".to_owned()];
 conditions.extend(financial_checks.iter().map(|query|format!("NOT EXISTS({query})")));conditions.join(" AND ")
}

pub async fn dispatch(req:&Request,env:&Env)->Result<Response>{
 if req.method().to_string()!="DELETE"{return err(405,"METHOD_NOT_ALLOWED");}
 if !crate::client_runtime::identity(env){return err(503,"IDENTITY_PREVIEW_DISABLED");}
 let header=req.headers().get("authorization")?.unwrap_or_default();let Some(token)=bearer(&header)else{return err(401,"ACCOUNT_AUTH_REQUIRED")};
 let hash=sha256_hex(token);let storage=Storage::new(env);let Some(p)=storage.account(&hash,&now()?).await?else{return err(401,"ACCOUNT_SESSION_EXPIRED")};let id=p.id;let db=storage.hotels()?;
 if db.prepare(HAS_TRIPS).bind(&[n(id)])?.first::<Value>(None).await?.is_some(){return err(409,"ACCOUNT_HAS_TRIPS");}
 let tables=db.prepare(TABLES).all().await?.results::<Value>()?;
 let mut identity_tables=Vec::new();let mut financial_checks=Vec::new();
 for row in tables{
  let Some(table)=row["name"].as_str().filter(|t|identifier(t))else{continue};
  if !financial(table)&&!identity(table){continue;}
  let columns=db.prepare(format!("PRAGMA table_info(\"{table}\")")).all().await?.results::<Value>()?;
  if financial(table){
   for column in columns.iter().filter_map(|c|c["name"].as_str()).filter(|c|matches!(*c,"pilgrim_id"|"referrer_pilgrim_id"|"redeemer_pilgrim_id"|"invitee_id"|"referrer_id")){
    let query=format!("SELECT 1 FROM \"{table}\" WHERE \"{column}\"=?1");
    if db.prepare(&query).bind(&[n(id)])?.first::<Value>(None).await?.is_some(){return err(409,"ACCOUNT_HAS_FINANCIAL_HISTORY");}
    financial_checks.push(query);
   }
  }
  if identity(table)&&columns.iter().any(|c|c["name"].as_str()==Some("pilgrim_id"))&&table!="iumrah_account_sessions"{identity_tables.push(table.to_owned());}
 }
 if db.prepare(SECURITY).bind(&[n(id)])?.first::<Value>(None).await?.is_some(){return err(409,"ACCOUNT_SECURITY_REVIEW_REQUIRED");}
 let key=format!("care-pilgrim:{id}");let account_key=format!("account:{id:08}");
 let attachments=db.prepare(ATTACHMENTS).bind(&[s(&key),s(&account_key)])?.all().await?.results::<Value>()?;
 if !attachments.is_empty() && storage.hotel_media().is_err() {return err(503,"DOCUMENT_STORAGE_NOT_CONFIGURED")}
 let now=now()?;let guard=guard(&financial_checks);
 let mut batch=Vec::new();
 if crate::client_runtime::live(env) {
     batch.push(db.prepare(format!("INSERT OR IGNORE INTO ios_deleted_chat_objects(object_key,queued_at) SELECT object_key,?3 FROM business_chat_attachments WHERE booking_id IN (?4,?5) AND object_key<>'' AND {guard}")).bind(&[n(id),s(&hash),s(&now),s(&key),s(&account_key)])?);
 }
 for table in ["business_chat_messages","business_chat_attachments","business_chat_threads"] {
  batch.push(db.prepare(format!("DELETE FROM {table} WHERE booking_id IN (?4,?5) AND {guard}")).bind(&[n(id),s(&hash),s(&now),s(&key),s(&account_key)])?);
 }
 // Session rows are kept until the final DELETE: they authenticate the entire
 // transaction and are removed by the canonical ON DELETE CASCADE relationship.
 for table in identity_tables {batch.push(db.prepare(format!("DELETE FROM \"{table}\" WHERE pilgrim_id=?1 AND {guard}")).bind(&[n(id),s(&hash),s(&now)])?);}
 batch.push(db.prepare(format!("DELETE FROM pilgrims WHERE id=?1 AND {guard} RETURNING id")).bind(&[n(id),s(&hash),s(&now)])?);
 let results=db.batch(batch).await?;
 let deleted=results.last().ok_or_else(||worker::Error::RustError("missing deletion result".into()))?.results::<Value>()?;
 if deleted.len()!=1{return err(409,"ACCOUNT_DELETE_CONFLICT");}
 if crate::client_runtime::live(env) && !attachments.is_empty() {let _=drain(env).await;}
 Response::from_json(&json!({"ok":true}))
}

pub async fn drain(env:&Env)->Result<()>{
 let db=env.d1("HOTELS_DB")?;
 let rows=db.prepare("SELECT object_key FROM ios_deleted_chat_objects o WHERE NOT EXISTS (SELECT 1 FROM business_chat_attachments a WHERE a.object_key=o.object_key) ORDER BY queued_at LIMIT 24").all().await?.results::<Value>()?;
 if rows.is_empty(){return Ok(())}
 let bucket=env.bucket("HOTELS_MEDIA")?;
 for row in rows{
  let Some(path)=row["object_key"].as_str()else{continue};
  if !path.starts_with("chat/")||path.contains(".."){continue}
  bucket.delete(path).await?;
  db.prepare("DELETE FROM ios_deleted_chat_objects WHERE object_key=?").bind(&[s(path)])?.run().await?;
 }
 Ok(())
}
