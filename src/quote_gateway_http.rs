//! Token-authorized, server-only post-booking pricing report handoff.
//! D1 transaction protects the immutable report from concurrent writers.
use chrono::{DateTime,Utc};
use kepler_pricing::{booking_quote,seal};
use serde_json::{json,Value};
use wasm_bindgen::JsValue;
use worker::{D1Database,Env,Request,Response,Result};
pub const SCHEMA:&str="CREATE TABLE IF NOT EXISTS pending_package_pricing_reports (booking_id TEXT PRIMARY KEY NOT NULL, quote_id TEXT NOT NULL, pricing_version TEXT NOT NULL, pricing_snapshot_json TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)";
pub const INDEX:&str="CREATE INDEX IF NOT EXISTS idx_pending_package_pricing_reports_quote_id ON pending_package_pricing_reports(quote_id)";
pub const AUTH:&str="SELECT id,payload_json FROM bookings WHERE id=?1 AND access_token_hash=?2 LIMIT 1";
pub const FIND_APPROVAL:&str="SELECT r.revision,r.adults,r.rooms,v.snapshot_json FROM business_offers o JOIN client_package_room_requests r ON r.package_id=o.id JOIN client_saved_package_versions v ON v.package_id=r.package_id AND v.revision=r.revision WHERE o.id=? AND o.request_hash=? AND o.source='client' AND o.state='active' AND r.state='approved' ORDER BY r.revision DESC LIMIT 20";
pub const VERIFY_APPROVAL:&str="SELECT r.adults,r.rooms,v.snapshot_json FROM business_offers o JOIN client_package_room_requests r ON r.package_id=o.id JOIN client_saved_package_versions v ON v.package_id=r.package_id AND v.revision=r.revision WHERE o.id=? AND r.revision=? AND o.source='client' AND o.state IN ('active','converted') AND r.state='approved'";
// INSERT...SELECT ensures no pending row is created over a committed report.
// Do not overwrite an immutable quote, even if a later proof has the same id.
pub const QUEUE:&str="INSERT INTO pending_package_pricing_reports(booking_id,quote_id,pricing_version,pricing_snapshot_json,created_at,updated_at) SELECT ?1,?2,?3,?4,?5,?5 WHERE NOT EXISTS(SELECT 1 FROM pilgrim_trips WHERE booking_id=?1 AND pricing_snapshot_json IS NOT NULL AND TRIM(pricing_snapshot_json) NOT IN ('','{}')) ON CONFLICT(booking_id) DO NOTHING";
pub const ATTACH:&str="UPDATE pilgrim_trips SET pricing_snapshot_json=(SELECT pricing_snapshot_json FROM pending_package_pricing_reports WHERE booking_id=?1 AND quote_id=?2),updated_at=?3 WHERE booking_id=?1 AND (pricing_snapshot_json IS NULL OR TRIM(pricing_snapshot_json) IN ('','{}')) AND EXISTS(SELECT 1 FROM pending_package_pricing_reports WHERE booking_id=?1 AND quote_id=?2)";
pub const CLEAR:&str="DELETE FROM pending_package_pricing_reports WHERE booking_id=?1 AND quote_id=?2 AND EXISTS(SELECT 1 FROM pilgrim_trips WHERE booking_id=?1 AND JSON_VALID(pricing_snapshot_json) AND CASE WHEN JSON_VALID(pricing_snapshot_json) THEN JSON_EXTRACT(pricing_snapshot_json,'$.quoteId') END=?2)";
fn s(v:&str)->JsValue{JsValue::from_str(v)}
fn err(status:u16,e:&str)->Result<Response>{Ok(Response::from_json(&json!({"ok":false,"error":e}))?.with_status(status))}
pub fn is_path(p:&str)->bool{p.strip_prefix("/api/package/quote/commit/").is_some_and(valid_booking_id)}
pub fn valid_booking_id(id:&str)->bool{let b=id.as_bytes();b.len()==16&&b.starts_with(b"IUM-")&&b[4..8].iter().all(u8::is_ascii_digit)&&b[8]==b'-'&&b[9..].iter().all(|c|c.is_ascii_uppercase()||matches!(*c,b'2'..=b'9'))}
pub fn clock()->Result<(DateTime<Utc>,String)>{let stamp=js_sys::Date::new_0().to_iso_string().as_string().ok_or_else(||worker::Error::RustError("clock unavailable".into()))?;let t=DateTime::parse_from_rfc3339(&stamp).map_err(|_|worker::Error::RustError("clock unavailable".into()))?.with_timezone(&Utc);Ok((t,stamp))}
pub fn setting(env:&Env,k:&str)->String{env.secret(k).ok().map(|v|v.to_string()).or_else(||env.var(k).ok().map(|v|v.to_string())).unwrap_or_default()}
pub fn key(env:&Env,dedicated_only:bool)->std::result::Result<[u8;32],&'static str>{let d=setting(env,"PACKAGE_QUOTE_SEAL_KEY");if dedicated_only&&d.trim().is_empty(){return Err("QUOTE_SEAL_NOT_CONFIGURED")}seal::quote_key(&d,&setting(env,"IGNAV_API_KEY"))}
fn parse(v:&Value)->Value{v.as_str().and_then(|s|serde_json::from_str::<Value>(s).ok()).filter(Value::is_object).unwrap_or_else(||json!({}))}
fn field<'a>(v:&'a Value,k:&str)->&'a str{v[k].as_str().unwrap_or("")}
fn room_match(row:&Value,t:&Value,rooms:&[Value])->bool{let saved=parse(&row["snapshot_json"]);booking_quote::room_approval_matches(&saved,row,t,rooms)}
pub async fn verify_approval(env:&Env,a:&Value,t:&Value,rooms:&[Value])->Result<bool>{
 let Ok(db)=env.d1("BOOKINGS_DB")else{return Ok(false)};
 let Some(rev)=a["revision"].as_u64()else{return Ok(false)};
 let row=db.prepare(VERIFY_APPROVAL).bind(&[s(field(a,"packageID")),JsValue::from_f64(rev as f64)])?.first::<Value>(None).await?;
 Ok(row.is_some_and(|v|room_match(&v,t,rooms)))
}
pub(crate) async fn attach(db:&D1Database,id:&str,snap:&Value,now:&str)->Result<std::result::Result<&'static str,&'static str>>{
 for sql in [SCHEMA,INDEX]{db.prepare(sql).run().await?;}
 let quote=field(snap,"quoteId");let version=field(snap,"pricingVersion");if quote.is_empty()||version.is_empty(){return Ok(Err("INVALID_QUOTE_PROOF"))}
 let report=snap.to_string();
 let queries=vec![
  db.prepare(crate::booking_identity::READ_PRICE).bind(&[s(id)])?,
  db.prepare(crate::booking_identity::PENDING_PRICE).bind(&[s(id)])?,
  db.prepare(QUEUE).bind(&[s(id),s(quote),s(version),s(&report),s(now)])?,
  db.prepare(ATTACH).bind(&[s(id),s(quote),s(now)])?,
  db.prepare(crate::booking_identity::READ_PRICE).bind(&[s(id)])?,
  db.prepare(crate::booking_identity::PENDING_PRICE).bind(&[s(id)])?,
  db.prepare(CLEAR).bind(&[s(id),s(quote)])?,
 ];
 let res=db.batch(queries).await?;
 let first=|i:usize|->Result<Option<Value>>{Ok(res[i].results::<Value>()?.into_iter().next())};
 let initial=first(0)?.map(|r|parse(&r["pricing_snapshot_json"]));let prior=first(1)?;
 if initial.as_ref().is_some_and(|v|v.as_object().is_some_and(|o|!o.is_empty())){
  return Ok(if initial.as_ref().is_some_and(|r|r["quoteId"]==quote){Ok("idempotent")}else{Err("PRICING_REPORT_ALREADY_COMMITTED")})
 }
 if prior.as_ref().is_some_and(|v|v["quote_id"]!=quote){return Ok(Err("PRICING_REPORT_PENDING_CONFLICT"))}
 if let Some(row)=first(4)?{
  let val=parse(&row["pricing_snapshot_json"]);return Ok(if val["quoteId"]==quote{Ok("committed")}else{Err("PRICING_REPORT_ALREADY_COMMITTED")})
 }
 Ok(if first(5)?.is_some_and(|v|v["quote_id"]==quote){Ok("pending")}else{Err("PRICING_REPORT_PENDING_CONFLICT")})
}
pub async fn dispatch(mut req:Request,env:&Env)->Result<Response>{
 if req.method().to_string()!="POST"{return err(405,"METHOD_NOT_ALLOWED")}
 if !crate::client_runtime::live(env) && !crate::hotel_http::fixture_enabled(env){return err(503,"PACKAGE_PREVIEW_DISABLED")}
 let path=req.path();let id=path.strip_prefix("/api/package/quote/commit/").unwrap_or("");
 let Ok(bookings)=env.d1("BOOKINGS_DB")else{return err(503,"BOOKING_DB_NOT_CONFIGURED")};
 let Ok(hotels)=env.d1("HOTELS_DB")else{return err(503,"HOTELS_DB_NOT_CONFIGURED")};
 let raw=req.bytes().await?;if raw.len()>100_000{return err(413,"REQUEST_TOO_LARGE")}
 let Ok(body)=serde_json::from_slice::<Value>(&raw)else{return err(400,"INVALID_JSON")};
 let proof=field(&body,"quoteProof").trim();if proof.is_empty()||proof.len()>80000{return err(400,"QUOTE_PROOF_REQUIRED")}
 let token=req.headers().get("x-booking-token")?.unwrap_or_default();let token=token.trim();
 if !(24..=128).contains(&token.len()) {return err(404,"BOOKING_NOT_FOUND")}
 let Some(row)=crate::booking_recovery_http::read(&bookings,AUTH,id,&kepler_identity::sha256_hex(token)).await?else{return err(404,"BOOKING_NOT_FOUND")};
 let (now,stamp)=clock()?;let k=match key(env,false){Ok(k)=>k,Err(e)=>return err(503,e)};
 let snapshot=match seal::unseal(proof,&k,now){Ok(v)=>v,Err(e)=>return err(if e=="QUOTE_EXPIRED"{409}else{400},e)};
 let b=parse(&row["payload_json"]);let booking=if b["booking"].is_object(){&b["booking"]}else{&b};
 if let Err(e)=booking_quote::assert_booking(booking,&snapshot){return err(if e=="SANDBOX_QUOTE_NOT_BOOKABLE"{400}else{409},e)}
 // Because the original commit path only attaches to an already-created booking,
 // old q1 proofs without the newer bookingContract retain their legacy contract.
 if snapshot["bookingContract"].is_object(){
  let t=&snapshot["context"]["travelers"];
  let approved=if t["adults"].as_u64().unwrap_or(0)>t["rooms"].as_u64().unwrap_or(0).saturating_mul(5){
   verify_approval(env,&snapshot["roomApproval"],t,snapshot["nuiteeRooms"].as_array().map(Vec::as_slice).unwrap_or(&[])).await?
  }else{false};
  if let Err(e)=booking_quote::verify_booking(booking,&snapshot,approved){return err(409,e)}
 }
 let disposition=match attach(&hotels,id,&snapshot,&stamp).await?{Ok(v)=>v,Err(e)=>return err(409,e)};
 Ok(Response::from_json(&json!({"ok":true,"bookingID":id,"quoteId":snapshot["quoteId"],"pricingVersion":snapshot["pricingVersion"],"pending":disposition=="pending","disposition":disposition}))?.with_status(if disposition=="pending"{202}else{200}))
}
