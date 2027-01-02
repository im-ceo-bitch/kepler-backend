//! Exact flight detail and customer-facing published recommendations.
use kepler_flight::{matching_detail, DetailQuery};
use serde_json::{json, Value};
use worker::{Env, Request, Response, Result};
fn response(status:u16,detail:Option<Value>,reason:Option<&str>)->Result<Response>{
    let mut body=json!({"detail":detail});if let Some(reason)=reason{body["reason"]=json!(reason);}
    Ok(Response::from_json(&body)?.with_status(status))
}
// Receipt time belongs to this envelope. The independent provider timestamp
// in detail.updatedAt may be old or missing and must never be replaced here.
fn observed_detail(payload: &Value, query: &DetailQuery, now_ms: i64) -> Result<Response> {
    let Some(detail) = matching_detail(payload, query, now_ms) else {
        return response(200, None, Some("no_match"));
    };
    let observed = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(now_ms as f64));
    if !observed.get_time().is_finite() {
        return response(503, None, Some("request_failed"));
    }
    let timestamp = observed.to_iso_string().as_string()
        .ok_or_else(|| worker::Error::RustError("invalid observation time".into()))?;
    Response::from_json(&json!({"detail":detail, "observedAt":timestamp}))
}
pub async fn detail(req:&Request,env:&Env)->Result<Response>{
    if req.method().to_string()!="GET" {let mut r=response(405,None,Some("method_not_allowed"))?;r.headers_mut().set("allow","GET")?;return Ok(r);}
    let url=req.url()?;
    let get=|name:&str|url.query_pairs().find(|(k,_)|k==name).map(|(_,v)|v.into_owned()).unwrap_or_default();
    let Some(q)=DetailQuery::parse(&get("number"),&get("date"),&get("origin"),&get("destination"),&get("time")) else{return response(400,None,Some("invalid_request"));};
    if crate::client_runtime::live(env)||env.var("KEPLER_FLIGHT_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()!=Some("local-fixtures-v1"){
        return match crate::aero_provider::request_detail(env,&q).await {
            Ok(payload)=>observed_detail(&payload,&q,js_sys::Date::now() as i64),
            Err(reason)=>response(200,None,Some(reason)),
        };
    }
    let raw=env.var("KEPLER_FLIGHT_FIXTURE_PAYLOAD")?.to_string();
    if raw.len()>262144{return response(503,None,Some("request_failed"));}
    let payload:Value=serde_json::from_str(&raw).map_err(|_|worker::Error::RustError("invalid local fixture".into()))?;
    // Fixture time is deliberate and confined to the local workerd test config.
    let now=env.var("KEPLER_FLIGHT_FIXTURE_NOW")?.to_string().parse::<i64>().map_err(|_|worker::Error::RustError("invalid local fixture clock".into()))?;
    observed_detail(&payload,&q,now)
}

pub const CURATED_UMRAH: &str = "SELECT * FROM curated_flight_offers WHERE published=1 AND outbound_date BETWEEN ?1 AND ?2 AND ((inbound_origin IS NULL AND outbound_origin=?3 AND outbound_destination IN ('JED','MED')) OR (inbound_origin IS NULL AND outbound_origin IN ('JED','MED') AND outbound_destination=?3) OR (inbound_origin IS NOT NULL AND outbound_origin=?3 AND inbound_destination=?3)) ORDER BY priority ASC,per_traveler_fare ASC,outbound_date ASC LIMIT 300";
pub const CURATED_EXACT: &str = "SELECT * FROM curated_flight_offers WHERE published=1 AND outbound_origin=?1 AND outbound_destination=?2 AND COALESCE(inbound_origin,'')=COALESCE(?3,'') AND COALESCE(inbound_destination,'')=COALESCE(?4,'') AND outbound_date BETWEEN ?5 AND ?6 ORDER BY priority ASC,per_traveler_fare ASC,outbound_date ASC LIMIT 24";
fn catalog_error(status:u16,error:&str)->Result<Response>{Ok(Response::from_json(&json!({"ok":false,"error":error}))?.with_status(status))}
pub async fn recommendations(req:&Request,env:&Env)->Result<Response>{
    if req.method().to_string()!="GET"{let mut r=catalog_error(405,"METHOD_NOT_ALLOWED")?;r.headers_mut().set("allow","GET")?;return Ok(r);}
    if !crate::client_runtime::live(env)&&env.var("KEPLER_FLIGHT_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()!=Some("local-fixtures-v1"){return catalog_error(503,"HOTELS_DB_NOT_CONFIGURED");}
    use wasm_bindgen::JsValue;
    use kepler_flight::{valid_airport,valid_day,public_recommendation};
    let url=req.url()?;let get=|name:&str|url.query_pairs().find(|(k,_)|k==name).map(|(_,v)|v.into_owned());
    let now=js_sys::Date::new_0().to_iso_string().as_string().ok_or_else(||worker::Error::RustError("clock unavailable".into()))?;
    let from=get("from").filter(|s|!s.is_empty()).unwrap_or_else(||now[..10].to_string());let to=get("to").filter(|s|!s.is_empty()).unwrap_or_else(||"9999-12-31".into());
    if !valid_day(&from)||!valid_day(&to)||from>to{return catalog_error(400,"INVALID_CURATED_RANGE");}
    let db=env.d1("HOTELS_DB")?;let s=|v:&str|JsValue::from_str(v);
    let stmt=if let Some(origin)=get("umrah_origin"){
        let Some(origin)=valid_airport(&origin) else{return catalog_error(400,"INVALID_CURATED_ROUTE")};
        db.prepare(CURATED_UMRAH).bind(&[s(&from),s(&to),s(&origin)])?
    }else{
        let Some(o)=get("outbound_origin").as_deref().and_then(valid_airport) else{return catalog_error(400,"INVALID_CURATED_ROUTE")};
        let Some(d)=get("outbound_destination").as_deref().and_then(valid_airport) else{return catalog_error(400,"INVALID_CURATED_ROUTE")};
        if o==d{return catalog_error(400,"INVALID_CURATED_ROUTE");}
        let i=get("inbound_origin");let j=get("inbound_destination");
        let opt=|raw:Option<String>|match raw{None=>Some(JsValue::NULL),Some(v)=>valid_airport(&v).map(|a|s(&a))};
        let (Some(i),Some(j))=(opt(i),opt(j)) else{return catalog_error(400,"INVALID_CURATED_ROUTE")};
        db.prepare(CURATED_EXACT).bind(&[s(&o),s(&d),i,j,s(&from),s(&to)])?
    };
    let rows=stmt.all().await?.results::<Value>()?;
    let ms=js_sys::Date::now() as i64;let recommendations:Vec<_>=rows.iter().filter_map(|r|public_recommendation(r,ms)).collect();
    Response::from_json(&json!({"ok":true,"recommendations":recommendations,"generatedAt":now}))
}
