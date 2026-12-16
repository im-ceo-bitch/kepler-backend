//! Owner-controlled, read-only public booking shares; isolated preview only.
use kepler_identity::{random_token,sha256_hex};
use kepler_package::booking_share;
use serde_json::{json,Value};
use wasm_bindgen::JsValue;
use worker::{Env,Request,Response,Result,D1Database};
pub const OWNER_TOKEN:&str="SELECT id FROM bookings WHERE id=?1 AND access_token_hash=?2 LIMIT 1";
pub const SESSION:&str="SELECT pilgrim_id FROM iumrah_account_sessions WHERE token_hash=?1 AND revoked_at IS NULL AND expires_at>?2 LIMIT 1";
pub const LINK:&str="SELECT booking_id FROM pilgrim_trips WHERE booking_id=?1 AND pilgrim_id=?2 LIMIT 1";
pub const EXISTS:&str="SELECT id FROM bookings WHERE id=?1 LIMIT 1";
pub const LOAD_SHARE:&str="SELECT booking_id,expires_at,revoked_at FROM booking_public_shares WHERE token_hash=?1 LIMIT 1";
pub const LOAD_BOOKING:&str="SELECT status,payload_json FROM bookings WHERE id=?1 LIMIT 1";
pub const REVOKE:&str="UPDATE booking_public_shares SET revoked_at=?1 WHERE booking_id=?2 AND revoked_at IS NULL";
pub const CREATE:&str="INSERT INTO booking_public_shares (token_hash,booking_id,created_at,expires_at,revoked_at) VALUES (?1,?2,?3,?4,NULL)";
pub const OPERATION:&str="SELECT status FROM pilgrim_trips WHERE booking_id=?1 LIMIT 1";
pub const FLIGHTS:&str="SELECT direction,airline_name,flight_number,departure_airport_iata,arrival_airport_iata,scheduled_departure_local,scheduled_arrival_local,verified_at FROM trip_flights WHERE booking_id=?1";
pub const DOCUMENTS:&str="SELECT d.document_kind AS kind, COALESCE(p.publication_status,'published') AS state, COALESCE(p.slots_json,'[]') AS slots FROM booking_travel_documents d LEFT JOIN booking_document_publication_v3 p ON p.document_id=d.id AND p.booking_id=d.booking_id WHERE d.booking_id=?1 AND d.document_kind IN ('visa','ticket')";
pub const PEOPLE:&str="SELECT COUNT(*) AS n FROM booking_travelers WHERE booking_id=?1";
fn s(v:&str)->JsValue{JsValue::from_str(v)}
fn iso(ms:f64)->Result<String>{js_sys::Date::new(&JsValue::from_f64(ms)).to_iso_string().as_string().ok_or_else(||worker::Error::RustError("clock unavailable".into()))}
pub fn is_path(path:&str)->bool{kepler_routing::public_trip_share(path)}
fn response(status:u16,body:Value)->Result<Response>{let mut r=Response::from_json(&body)?.with_status(status);r.headers_mut().set("referrer-policy","no-referrer")?;r.headers_mut().set("cache-control","no-store")?;Ok(r)}
fn error(status:u16,code:&str)->Result<Response>{response(status,json!({"ok":false,"error":code}))}
async fn owner(req:&Request,db:&D1Database,hotels:&D1Database,id:&str,now:&str)->Result<bool>{
    let token=req.headers().get("x-booking-token")?.unwrap_or_default();let token=token.trim();
    if (24..=128).contains(&token.encode_utf16().count())&&db.prepare(OWNER_TOKEN).bind(&[s(id),s(&sha256_hex(token))])?.first::<Value>(None).await?.is_some(){return Ok(true);}
    let auth=req.headers().get("authorization")?.unwrap_or_default();let mut parts=auth.split_whitespace();let (Some(kind),Some(token))=(parts.next(),parts.next())else{return Ok(false)};
    if !kind.eq_ignore_ascii_case("Bearer")||parts.next().is_some()||!(16..=256).contains(&token.encode_utf16().count()){return Ok(false);}
    let row=hotels.prepare(SESSION).bind(&[s(&sha256_hex(token)),s(now)])?.first::<Value>(None).await?;
    let Some(pid)=row.and_then(|r|r["pilgrim_id"].as_u64()).filter(|n|*n>0&&*n<=9_007_199_254_740_991)else{return Ok(false);};
    if hotels.prepare(LINK).bind(&[s(id),JsValue::from_f64(pid as f64)])?.first::<Value>(None).await?.is_none(){return Ok(false);}
    Ok(db.prepare(EXISTS).bind(&[s(id)])?.first::<Value>(None).await?.is_some())
}
pub async fn dispatch(req:&Request,env:&Env)->Result<Response>{
    // Same isolated fixtures gate as the existing booking/account handlers.
    if env.var("KEPLER_IDENTITY_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()!=Some("local-fixtures-v1"){return error(503,"SHARING_UNAVAILABLE");}
    match inner(req,env).await{Ok(r)=>Ok(r),Err(_)=>error(503,"SHARING_UNAVAILABLE")}
}
async fn inner(req:&Request,env:&Env)->Result<Response>{
    let db=env.d1("BOOKINGS_DB")?;let hotels=env.d1("HOTELS_DB")?;let path=req.path();let method=req.method().to_string();
    if !is_path(&path){return error(404,"NOT_FOUND");}
    if let Some(token)=path.strip_prefix("/api/package/shares/"){
        if method!="GET"{return error(405,"METHOD_NOT_ALLOWED");}
        let Some(share)=db.prepare(LOAD_SHARE).bind(&[s(&sha256_hex(token))])?.first::<Value>(None).await?else{return error(404,"LINK_UNAVAILABLE");};
        let expires=js_sys::Date::parse(share["expires_at"].as_str().unwrap_or(""));
        // Fail closed for malformed expiry timestamps instead of exposing an indefinite link.
        if share["revoked_at"].as_str().is_some_and(|v|!v.is_empty())||!expires.is_finite()||expires<=js_sys::Date::now(){return error(404,"LINK_UNAVAILABLE");}
        let Some(id)=share["booking_id"].as_str()else{return error(404,"LINK_UNAVAILABLE");};
        let Some(row)=db.prepare(LOAD_BOOKING).bind(&[s(id)])?.first::<Value>(None).await?else{return error(404,"LINK_UNAVAILABLE");};
        let mut trip=booking_share::project(&row);
        let op=hotels.prepare(OPERATION).bind(&[s(id)])?.first::<Value>(None).await?;
        let flights=hotels.prepare(FLIGHTS).bind(&[s(id)])?.all().await?.results::<Value>()?;
        let docs=hotels.prepare(DOCUMENTS).bind(&[s(id)])?.all().await?.results::<Value>()?;
        let count=hotels.prepare(PEOPLE).bind(&[s(id)])?.first::<Value>(None).await?.and_then(|r|r["n"].as_u64()).unwrap_or(0);
        booking_share::operations(&mut trip,&row,op.as_ref(),&flights,&docs,count);
        return response(200,json!({"ok":true,"trip":trip}));
    }
    if !matches!(method.as_str(),"POST"|"DELETE"){return error(405,"METHOD_NOT_ALLOWED");}
    let Some(id)=path.strip_prefix("/api/package/booking/").and_then(|v|v.strip_suffix("/share"))else{return error(404,"NOT_FOUND");};
    let now=iso(js_sys::Date::now())?;if !owner(req,&db,&hotels,id,&now).await?{return error(404,"NOT_FOUND");}
    if method=="DELETE"{db.prepare(REVOKE).bind(&[s(&now),s(id)])?.run().await?;return response(200,json!({"ok":true,"revoked":true}));}
    let token=random_token().ok_or_else(||worker::Error::RustError("entropy unavailable".into()))?;let ms=js_sys::Date::now();let now=iso(ms)?;let expiry=iso(ms+180.0*86_400_000.0)?;
    db.prepare(CREATE).bind(&[s(&sha256_hex(&token)),s(id),s(&now),s(&expiry)])?.run().await?;
    response(201,json!({"ok":true,"shareURL":format!("https://iumrah.app/s/{token}"),"expiresAt":expiry,"permissions":"viewer"}))
}
