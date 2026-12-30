//! Calendar observations and selected published fares; D1 only.
use kepler_flight::{CalendarQuery,calendar_response,resolve_selection,storefront_board,valid_airport};
use serde_json::{json,Value};
use wasm_bindgen::JsValue;
use worker::{Env,Request,Response,Result};
pub const CLEAN_SEARCH: &str = "DELETE FROM flight_search_cache WHERE fresh_until <= ?1 OR outbound_date < ?2";
pub const CLEAN_CALENDAR: &str = "DELETE FROM flight_calendar_fares WHERE delete_after < ?1 OR outbound_date < ?1";
pub const CLEAN_LOCKS: &str = "DELETE FROM flight_search_locks WHERE expires_at <= ?1";
async fn cleanup_cache(db:&worker::D1Database,now:&str)->Result<()> {
 let today=&now[..10];
 db.prepare(CLEAN_SEARCH).bind(&[s(now),s(today)])?.run().await?;
 db.prepare(CLEAN_CALENDAR).bind(&[s(today)])?.run().await?;
 db.prepare(CLEAN_LOCKS).bind(&[s(now)])?.run().await?;
 Ok(())
}
pub const CALENDAR_CACHE: &str = "SELECT outbound_date,inbound_date,min_total_fare,min_per_traveler_fare,currency,observed_at FROM flight_calendar_fares WHERE outbound_origin=?1 AND outbound_destination=?2 AND COALESCE(inbound_origin,'')=COALESCE(?3,'') AND COALESCE(inbound_destination,'')=COALESCE(?4,'') AND passenger_signature=?5 AND cabin_class=?6 AND outbound_date BETWEEN ?7 AND ?8 AND (?9 IS NULL OR outbound_date=?9) AND delete_after>=?10 AND outbound_date>=?10 ORDER BY outbound_date ASC,min_per_traveler_fare ASC";
pub const CALENDAR_CURATED: &str = "SELECT outbound_date,inbound_date,per_traveler_fare*?1 AS min_total_fare,per_traveler_fare AS min_per_traveler_fare,currency,observed_at,itinerary_json,outbound_origin,inbound_origin FROM curated_flight_offers WHERE published=1 AND journey_role='complete' AND outbound_origin=?2 AND outbound_destination=?3 AND COALESCE(inbound_origin,'')=COALESCE(?4,'') AND COALESCE(inbound_destination,'')=COALESCE(?5,'') AND cabin_class=?6 AND outbound_date BETWEEN ?7 AND ?8 AND (?9 IS NULL OR outbound_date=?9) ORDER BY outbound_date ASC,per_traveler_fare ASC";
pub const STOREFRONT: &str = "SELECT * FROM curated_flight_offers WHERE published=1 AND outbound_date>=?1 AND ((inbound_origin IS NULL AND (outbound_destination IN ('MED','JED') OR outbound_origin IN ('MED','JED'))) OR (inbound_origin IS NOT NULL AND outbound_destination IN ('MED','JED') AND inbound_origin IN ('MED','JED'))) ORDER BY priority ASC,outbound_date ASC,per_traveler_fare ASC,id ASC LIMIT ?2";
pub const PUBLISHED: &str = "SELECT * FROM curated_flight_offers WHERE id=?1 AND published=1 LIMIT 1";
fn s(v:&str)->JsValue{JsValue::from_str(v)}
fn opt(v:Option<&str>)->JsValue{v.map_or(JsValue::NULL,s)}
fn err(status:u16,error:&str)->Result<Response>{Ok(Response::from_json(&json!({"ok":false,"error":error}))?.with_status(status))}
pub fn is_path(path:&str)->bool{matches!(path,"/api/airports"|"/api/package/airports/board"|"/api/package/flights/calendar"|"/api/package/flights/recommendations/resolve"|"/api/package/storefront/flights")}
pub async fn dispatch(mut req:Request,env:&Env)->Result<Response>{
 let calendar=req.path().ends_with("/calendar");let storefront=req.path()=="/api/package/storefront/flights";let expected=if calendar||storefront||req.path()=="/api/airports"||req.path()=="/api/package/airports/board"{"GET"}else{"POST"};
 if req.method().to_string()!=expected{let mut r=err(405,"METHOD_NOT_ALLOWED")?;r.headers_mut().set("allow",expected)?;return Ok(r);}
 if !crate::client_runtime::live(env)&&env.var("KEPLER_FLIGHT_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()!=Some("local-fixtures-v1"){return err(503,"FLIGHT_PREVIEW_DISABLED");}
 if matches!(req.path().as_str(),"/api/airports"|"/api/package/airports/board"){return airports(&req,env).await}
 let now=js_sys::Date::new_0().to_iso_string().as_string().ok_or_else(||worker::Error::RustError("clock unavailable".into()))?;let ms=js_sys::Date::now() as i64;let db=env.d1("HOTELS_DB")?;
 if storefront{
  let url=req.url()?;let origin=url.query_pairs().find(|(k,_)|k=="origin").map(|(_,v)|v.into_owned()).unwrap_or_else(||"TAS".into());let Some(origin)=valid_airport(&origin)else{return err(400,"INVALID_ORIGIN")};
  let all=url.query_pairs().any(|(k,v)|k=="all"&&v=="1");let limit=if all{-1.0}else{300.0};
  let rows=db.prepare(STOREFRONT).bind(&[s(&now[..10]),JsValue::from_f64(limit)])?.all().await?.results::<Value>()?;
  return Response::from_json(&storefront_board(&rows,&origin,ms,&now,all));
 }
 if calendar{
  // Legacy calendar refresh is best effort; migration-provisioned tables are used.
  let _ = cleanup_cache(&db,&now).await;
  let params=req.url()?.query_pairs().map(|(k,v)|(k.into_owned(),v.into_owned())).collect();let Some(q)=CalendarQuery::parse(&params)else{return err(400,"INVALID_CALENDAR_QUERY")};
  let o=s(&q.outbound_origin);let d=s(&q.outbound_destination);let i=opt(q.inbound_origin.as_deref());let j=opt(q.inbound_destination.as_deref());let cabin=s(&q.cabin);let from=s(&q.from);let to=s(&q.to);let selected=opt(q.selected.as_deref());
  let cache=db.prepare(CALENDAR_CACHE).bind(&[o.clone(),d.clone(),i.clone(),j.clone(),s(&q.signature),cabin.clone(),from.clone(),to.clone(),selected.clone(),s(&now[..10])])?.all().await?.results::<Value>()?;
  let curated=db.prepare(CALENDAR_CURATED).bind(&[JsValue::from_f64(f64::from(q.travelers)),o,d,i,j,cabin,from,to,selected])?.all().await?.results::<Value>()?;
  return Response::from_json(&calendar_response(&q,cache,curated,ms,&now));
 }
 if req.headers().get("content-length")?.and_then(|v|v.parse::<usize>().ok()).is_some_and(|n|n>16384){return err(413,"REQUEST_TOO_LARGE");}
 let bytes=req.bytes().await?;if bytes.len()>16384{return err(413,"REQUEST_TOO_LARGE");}let Ok(body)=serde_json::from_slice::<Value>(&bytes)else{return err(400,"INVALID_JSON")};
 let mut rows=Vec::new();for key in ["completeID","outboundID","returnID"]{if let Some(id)=body[key].as_str(){let id=id.trim();if !id.is_empty()&&id.len()<=720{let id:String=id.chars().take(180).collect();if let Some(row)=db.prepare(PUBLISHED).bind(&[s(&id)])?.first::<Value>(None).await?{rows.push(row);}}}}
 match resolve_selection(&body,&rows,ms,&now){Ok(value)=>Response::from_json(&value),Err((status,code))=>err(status,code)}
}

const AIRPORT_MOVEMENTS:&str="SELECT flight_key,airline_code,flight_number,origin,destination,departure_at,arrival_at,schedule_observed_at,operational_status,operational_observed_at FROM flights WHERE departure_date BETWEEN ?2 AND ?3 AND (origin=?1 OR destination=?1) AND schedule_observed_at IS NOT NULL ORDER BY departure_date,flight_key LIMIT 6000";

async fn airports(req:&Request,env:&Env)->Result<Response>{
    use kepler_flight::airports::{board,search};
    let url=req.url()?;
    if !crate::client_runtime::live(env) && (crate::PRODUCTION_READY||!matches!(url.host_str(),Some("127.0.0.1"|"localhost"|"[::1]"))){
        return err(503,"FLIGHT_PREVIEW_DISABLED")
    }
    let get=|key:&str|url.query_pairs().find(|(k,_)|k==key).map(|(_,v)|v.into_owned()).unwrap_or_default();
    if req.path()=="/api/airports"{
        let limit=get("limit").parse::<usize>().unwrap_or(10);
        return Response::from_json(&json!({"airports":search(&get("q"),limit)}))
    }
    let Some(code)=valid_airport(&get("airport"))else{return err(400,"INVALID_AIRPORT")};
    let Ok(db)=env.d1("FLIGHTS_DB")else{return err(503,"FLIGHTS_DB_BINDING_MISSING")};
    let now=js_sys::Date::now() as i64;
    let Some(today)=chrono::DateTime::from_timestamp_millis(now).map(|d|d.date_naive())else{return err(503,"CLOCK_UNAVAILABLE")};
    let day=|n|s(&(today+chrono::Duration::days(n)).to_string());
    let rows=db.prepare(AIRPORT_MOVEMENTS).bind(&[s(&code),day(-2),day(2)])?.all().await?.results::<Value>()?;
    Response::from_json(&board(&code,&rows,now))
}
