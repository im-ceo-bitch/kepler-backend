//! Private, read-only adapter to the Business candidate. No production writes.
use crate::{business_http, operator_boundary, storage::Storage};
use kepler_identity::{cookie, staff_version_matches, verify_staff_token, STAFF_COOKIE};
use serde_json::{json, Value};
use worker::{Env, Request, Response, Result};
const ROOT:&str="/api/admin/hotels/operator-validation/v1/";
pub fn handles(path:&str)->bool {path.starts_with(ROOT)}
fn result(status:u16,value:Value)->Result<Response> {
    let mut response=Response::from_json(&value)?.with_status(status);
    response.headers_mut().set("cache-control","no-store")?;
    Ok(response)
}
fn failure(status:u16,code:&str)->Result<Response>{result(status,json!({"ok":false,"error":code}))}

pub async fn dispatch(mut req:Request, env:&Env)->Result<Response> {
    if !business_http::enabled(env) {
        return failure(503,"BUSINESS_PREVIEW_DISABLED");
    }
    if req.method().to_string()!="POST" {return failure(405,"METHOD_NOT_ALLOWED");}
    if req.headers().get("sec-fetch-site")?.as_deref()==Some("cross-site") ||
        req.headers().get("origin")?.is_some_and(|o|!req.url().is_ok_and(|u|u.origin().ascii_serialization()==o)) {
        return failure(403,"ORIGIN_NOT_ALLOWED");
    }
    let raw=cookie(&req.headers().get("cookie")?.unwrap_or_default(),STAFF_COOKIE).unwrap_or_default();
    let secret=business_http::key(env);
    let Some(claims)=verify_staff_token(&raw,&secret,(js_sys::Date::now()/1000.) as u64) else {
        return failure(401,"SESSION_REAUTH_REQUIRED");
    };
    if claims.role!="superadmin" || !staff_version_matches(&claims,Storage::new(env).staff_version().await?) ||
        !business_http::authorized(&req,env,&raw).await? {return failure(401,"SESSION_REAUTH_REQUIRED");}
    if req.headers().get("content-type")?.is_none_or(|h|h.split(';').next().map(str::trim)!=Some("application/json")) {
        return failure(415,"INVALID_CONTENT_TYPE");
    }
    let path=req.path();
    let cap=if path==format!("{ROOT}hotel-import"){512_000}else{32_000};
    if req.headers().get("content-length")?.is_none_or(|h|h.parse::<usize>().map_or(true,|n|n>cap)){return failure(413,"PAYLOAD_TOO_LARGE");}
    let bytes=req.bytes().await?;
    if bytes.len()>cap {return failure(413,"PAYLOAD_TOO_LARGE");}
    let body:Value=match serde_json::from_slice(&bytes){Ok(v)=>v,Err(_)=>return failure(400,"INVALID_JSON")};
    let action=path.strip_prefix(ROOT).unwrap_or("");
    let output = match action {
        "manual-price"=>kepler_pricing::operator_critical::manual(&body),
        "booking-price"=>{
            let Some(id)=body["bookingID"].as_str().filter(|id| !id.is_empty()&&id.len()<=180&&id.bytes().all(|b|b.is_ascii_alphanumeric()||b"_-.:".contains(&b)))else{return failure(400,"INVALID_BOOKING_ID")};
            let db=env.d1("HOTELS_DB")?;
            let row=business_http::query(&db,"SELECT pricing_snapshot_json FROM pilgrim_trips WHERE booking_id=?1 AND status NOT IN ('completed','cancelled') AND NOT EXISTS (SELECT 1 FROM booking_tombstones WHERE booking_id=?1)",&[id])?.first::<Value>(None).await?;
            let Some(snapshot)=row.and_then(|v|serde_json::from_str::<Value>(v["pricing_snapshot_json"].as_str()?).ok())else{return failure(404,"PRICING_SNAPSHOT_NOT_FOUND")};
            kepler_pricing::operator_critical::booking_edit(&snapshot,&body)
        },
        "departure" => {
            let today=((js_sys::Date::now()+10_800_000.0)/86_400_000.0).floor() as i64;
            operator_boundary::departure(&body,today)
        },
        "hotel-import"=>operator_boundary::hotel_import(&body),
        _=>return failure(404,"NOT_FOUND")
    };
    match output {Ok(value)=>result(200,json!({"ok":true,"result":value,"preview":true})),Err(code)=>failure(422,code)}
}
