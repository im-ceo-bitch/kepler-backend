//! Read-only FlightHubWorker public endpoints; existing FLIGHTS_DB schema and projections.
use kepler_flight::hub_public as hub;
use serde_json::{json,Value};
use wasm_bindgen::JsValue;
use worker::{D1Database,Env,Request,Response,Result};

pub const FLIGHT_WHERE: &str = "f.departure_date>=date('now','+5 hours') AND f.departure_date<=date('now','+5 hours','+30 days')";
pub const ITINERARY_WHERE: &str = "departure_date BETWEEN date('now','+5 hours') AND date('now','+5 hours','+30 days') AND ((origin IN ('TAS','FEG','NMA','AZN','SKD','BHK','KSQ','TMJ','UGC') AND destination IN ('JED','MED','TIF')) OR (destination IN ('TAS','FEG','NMA','AZN','SKD','BHK','KSQ','TMJ','UGC') AND origin IN ('JED','MED','TIF')))";
pub const DISCOVERY_WHERE: &str = "c.source='aviasales_data' AND julianday(c.expires_at)>julianday('now') AND c.departure_date BETWEEN date('now','+5 hours') AND date('now','+5 hours','+30 days') AND c.linked_itinerary_id IS NULL";
pub const FLIGHT_OFFERS: &str = "SELECT o.provider,o.fare_brand,o.amount_minor,o.currency,o.checked_at,o.expires_at,o.adults,o.children,o.infants,o.price_scope,o.baggage_checked_kg,o.baggage_cabin_kg,o.seats_left,o.source_url,(SELECT h.amount_minor FROM price_history h WHERE h.offer_id=o.id AND h.amount_minor!=o.amount_minor ORDER BY h.observed_at DESC LIMIT 1) AS previous_amount_minor FROM flight_offers o WHERE o.flight_id=? ORDER BY o.checked_at DESC LIMIT 20";
pub const SEGMENTS: &str = "SELECT s.segment_order,s.transfer_type,f.airline_code,f.flight_number,f.origin,f.destination,f.departure_at,f.arrival_at FROM flight_itinerary_segments s JOIN flights f ON f.id=s.flight_id WHERE s.itinerary_id=? ORDER BY s.segment_order";
pub const ITINERARY_OFFERS: &str = "SELECT o.provider,o.fare_brand,o.adults,o.children,o.infants,o.amount_minor,o.currency,o.price_scope,o.checked_at,o.expires_at,o.baggage_checked_kg,o.baggage_cabin_kg,o.seats_left,o.source_url FROM flight_itinerary_offers link JOIN flight_offers o ON o.id=link.offer_id WHERE link.itinerary_id=? ORDER BY o.checked_at DESC LIMIT 30";
pub const BUNDLES: &str = "SELECT provider,fare_brand,adults,children,infants,amount_minor,currency,price_scope,checked_at,expires_at,source_reference FROM flight_itinerary_bundle_offers WHERE itinerary_id=? ORDER BY checked_at DESC LIMIT 20";
pub const DISCOVERY_SELECT: &str = "SELECT c.discovery_key,c.origin,c.destination,c.departure_date,c.transfer_count,c.raw_price_minor,c.currency,c.observed_at,c.expires_at,d.details_json,d.quality FROM flight_discovery_cache c LEFT JOIN flight_discovery_details d ON d.source=c.source AND d.discovery_key=c.discovery_key";
pub const HISTORY_FLIGHT: &str = "SELECT id,flight_key,airline_code,flight_number,origin,destination,departure_date FROM flights WHERE flight_key=?";
pub const HISTORY_OFFERS: &str = "SELECT id,provider,fare_brand,amount_minor,currency,checked_at FROM flight_offers WHERE flight_id=? ORDER BY checked_at DESC LIMIT 50";
pub const HISTORY_OBSERVATIONS: &str = "SELECT h.offer_id,h.provider,h.amount_minor,h.currency,h.observed_at FROM price_history h JOIN flight_offers o ON o.id=h.offer_id WHERE o.flight_id=? ORDER BY h.observed_at DESC LIMIT 500";
pub const HISTORY_EVENTS: &str = "SELECT e.id,e.offer_id,e.previous_amount_minor,e.new_amount_minor,e.currency,e.source,e.observed_at,e.delivery_state FROM flight_price_change_outbox e JOIN flight_offers o ON o.id=e.offer_id WHERE o.flight_id=? ORDER BY e.observed_at DESC LIMIT 100";
pub const HISTORY_ATTEMPTS: &str = "SELECT provider,attempted_at,outcome,message FROM flight_monitor_attempts WHERE flight_key=? ORDER BY attempted_at DESC LIMIT 60";
pub const COUNTS: &str = "SELECT (SELECT COUNT(*) FROM flights WHERE departure_date BETWEEN date('now','+5 hours') AND date('now','+5 hours','+30 days')) AS flights,(SELECT COUNT(*) FROM flight_offers o JOIN flights f ON f.id=o.flight_id WHERE f.departure_date BETWEEN date('now','+5 hours') AND date('now','+5 hours','+30 days')) AS offers,(SELECT COUNT(*) FROM unmatched_observations) AS unmatched,(SELECT COUNT(*) FROM fare_review_queue WHERE reviewed_at IS NULL) AS review,(SELECT COUNT(DISTINCT f.id) FROM flights f JOIN flight_offers o ON o.flight_id=f.id WHERE f.departure_date BETWEEN date('now','+5 hours') AND date('now','+5 hours','+30 days') AND o.provider IN ('ignav','centrum','uzbekistan','flynas') AND julianday(o.checked_at)>=julianday('now',CASE WHEN o.provider='ignav' THEN '-4 hours' ELSE '-24 hours' END) AND (o.expires_at IS NULL OR julianday(o.expires_at)>julianday('now'))) AS priced_flights";
pub const LAST_RUNS: &str = "SELECT provider,checked_at,status,accepted,unmatched,rejected,message FROM monitor_runs WHERE id IN (SELECT id FROM (SELECT id,ROW_NUMBER() OVER(PARTITION BY provider ORDER BY checked_at DESC,rowid DESC) AS rank FROM monitor_runs) WHERE rank=1) ORDER BY provider";
pub const TRACKED: &str = "SELECT airline_code,COUNT(*) AS flights FROM flights WHERE departure_date BETWEEN date('now','+5 hours') AND date('now','+5 hours','+30 days') GROUP BY airline_code";
pub const SEARCH_RUNS: &str = "SELECT source,status,searched_at,items_count,message FROM flight_source_search_runs WHERE (source,searched_at) IN (SELECT source,MAX(searched_at) FROM flight_source_search_runs GROUP BY source) ORDER BY source";
fn s(v:&str)->JsValue{JsValue::from_str(v)}
fn n(v:i64)->JsValue{JsValue::from_f64(v as f64)}
fn err(status:u16,error:&str)->Result<Response>{Ok(Response::from_json(&json!({"ok":false,"error":error}))?.with_status(status))}
fn normalized_path(path:&str)->&str{path.strip_prefix("/api/flight-hub/").map(|_| &path["/api/flight-hub".len()..]).unwrap_or(path).trim_end_matches('/')}
pub fn is_path(path:&str)->bool{let p=normalized_path(path);matches!(p,"/health"|"/v1/public/status"|"/v1/public/flights"|"/v1/public/itineraries"|"/v1/public/discoveries"|"/v1/public/price-history")||p.starts_with("/v1/public/itineraries/")}
fn query(req:&Request)->Result<Vec<(String,String)>>{Ok(req.url()?.query_pairs().map(|(k,v)|(k.into_owned(),v.into_owned())).collect())}
fn param<'a>(q:&'a[(String,String)],key:&str)->&'a str{q.iter().find(|(k,_)|k==key).map(|(_,v)|v.as_str()).unwrap_or("")}
fn add_filter(where_sql:&mut String,args:&mut Vec<JsValue>,clause:&str,value:&str){if !value.is_empty(){where_sql.push_str(clause);args.push(s(value));}}
async fn rows(db:&D1Database,sql:&str,args:&[JsValue])->Result<Vec<Value>>{let stmt=db.prepare(sql);let stmt=if args.is_empty(){stmt}else{stmt.bind(args)?};stmt.all().await?.results::<Value>()}
async fn row(db:&D1Database,sql:&str,args:&[JsValue])->Result<Option<Value>>{let stmt=db.prepare(sql);let stmt=if args.is_empty(){stmt}else{stmt.bind(args)?};stmt.first::<Value>(None).await}
fn text<'a>(v:&'a Value,k:&str)->&'a str{v[k].as_str().unwrap_or("")}
fn configured(env:&Env,key:&str)->bool{env.secret(key).ok().map(|v|v.to_string()).or_else(||env.var(key).ok().map(|v|v.to_string())).is_some_and(|v|!v.is_empty())}
fn now_iso()->Result<String>{js_sys::Date::new_0().to_iso_string().as_string().ok_or_else(||worker::Error::RustError("clock unavailable".into()))}
fn allowed_origin(req:&Request)->Result<Option<String>>{Ok(req.headers().get("origin")?.filter(|v|matches!(v.as_str(),"https://iumrah.app"|"https://www.iumrah.app"|"https://iumrah.uz"|"https://www.iumrah.uz"|"https://iumrahproject.com"|"https://www.iumrahproject.com")))}
async fn detail(db:&D1Database,v:&Value,now:i64)->Result<Value>{let a=[s(text(v,"id"))];let seg=rows(db,SEGMENTS,&a).await?;let offers=rows(db,ITINERARY_OFFERS,&a).await?;let bundles=rows(db,BUNDLES,&a).await?;Ok(hub::present_itinerary(v,&seg,&offers,&bundles,now))}
fn catalog_query(q:&[(String,String)])->Option<(String,String,String)>{let o=param(q,"origin").trim().to_uppercase();let d=param(q,"destination").trim().to_uppercase();let date=param(q,"date").trim().to_owned();((o.is_empty()||hub::iata(&o))&&(d.is_empty()||hub::iata(&d))&&(date.is_empty()||hub::date_shape(&date))).then_some((o,d,date))}
async fn discoveries(db:&D1Database,q:&[(String,String)],o:&str,d:&str,date:&str)->Result<Value>{
 let limit=hub::discovery_number(param(q,"limit"),20,1,50).ok_or_else(||worker::Error::RustError("invalid pagination".into()))?;let page=hub::discovery_number(param(q,"page"),0,0,100).ok_or_else(||worker::Error::RustError("invalid pagination".into()))?;
 let mut w=DISCOVERY_WHERE.to_owned();let mut args=vec![];add_filter(&mut w,&mut args," AND c.origin=?",o);add_filter(&mut w,&mut args," AND c.destination=?",d);add_filter(&mut w,&mut args," AND c.departure_date=?",date);args.extend([n(limit),n(page*limit)]);
 let data=rows(db,&format!("{DISCOVERY_SELECT} WHERE {w} ORDER BY c.departure_date,c.observed_at DESC LIMIT ? OFFSET ?"),&args).await?;
 Ok(json!({"ok":true,"discoveries":data.iter().map(hub::present_discovery).collect::<Vec<_>>(),"page":page,"limit":limit}))
}
async fn dispatch_inner(req:&Request,env:&Env,path:&str)->Result<Response>{
 if req.method().to_string()=="OPTIONS"{return Ok(Response::empty()?.with_status(if allowed_origin(req)?.is_some(){204}else{403}));}
 if req.method().to_string()!="GET"{let mut r=err(405,"METHOD_NOT_ALLOWED")?;r.headers_mut().set("allow","GET, OPTIONS")?;return Ok(r);}
 if !crate::client_runtime::live(env)&&env.var("KEPLER_FLIGHT_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()!=Some("local-fixtures-v1"){return err(503,"FLIGHT_PREVIEW_DISABLED");}
 if path=="/health"{return Response::from_json(&json!({"ok":true,"service":"iumrah-backend","version":2,"database_connected":env.d1("FLIGHTS_DB").is_ok()}));}
 let Ok(db)=env.d1("FLIGHTS_DB")else{return err(503,"FLIGHTS_DB_BINDING_MISSING")};
 let q=query(req)?;let now=js_sys::Date::now() as i64;
 match path{
  "/v1/public/status"=>{
   let counts=row(&db,COUNTS,&[]).await?.unwrap_or(Value::Null);let last=rows(&db,LAST_RUNS,&[]).await?;let tracked=rows(&db,TRACKED,&[]).await?;let recent=rows(&db,SEARCH_RUNS,&[]).await?;
   let mut sources=Vec::new();for (name,ingest,search,code) in [("ignav",configured(env,"IGNAV_INGEST_TOKEN"),Some(configured(env,"IGNAV_API_KEY")),""),("aviasales_data",configured(env,"ADMIN_TOKEN"),Some(configured(env,"AVIASALES_DATA_TOKEN")||configured(env,"TRAVELPAYOUTS_API_TOKEN")),""),("aerodatabox",configured(env,"AERODATABOX_INGEST_TOKEN"),Some(configured(env,"AERODATABOX_RAPIDAPI_KEY")||(env.service("IUMRAH_AERO_REQUEST").is_ok()&&configured(env,"AERODATABOX_RAPIDAPI_KEY_BACKUP"))),""),("centrum",configured(env,"BOT_INGEST_TOKEN"),None,"C6"),("uzbekistan",configured(env,"BOT_INGEST_TOKEN"),None,"HY"),("flynas",configured(env,"BOT_INGEST_TOKEN"),None,"XY")]{
    let l=last.iter().find(|v|v["provider"]==name).unwrap_or(&Value::Null);let r=recent.iter().find(|v|v["source"]==name).unwrap_or(&Value::Null);let count=if code.is_empty(){Value::Null}else{json!(tracked.iter().find(|v|v["airline_code"]==code).and_then(|v|v["flights"].as_u64()).unwrap_or(0))};sources.push(hub::source_status(name,ingest,search,l,r,count,now));
   }return Response::from_json(&json!({"ok":true,"service":"iumrah-backend","counts":counts,"sources":sources,"generated_at":now_iso()?,"ready":true}));
  },
  "/v1/public/flights"=>{
   let o=param(&q,"origin").trim().to_uppercase();let d=param(&q,"destination").trim().to_uppercase();let a=param(&q,"airline").trim().to_uppercase();let date=param(&q,"date");if !date.is_empty()&&!hub::date_shape(date){return err(400,"INVALID_DATE");}if !a.is_empty()&&!hub::airline(&a){return err(400,"INVALID_AIRLINE");}
   let limit=hub::page_number(param(&q,"limit"),50,1,100);let page=hub::page_number(param(&q,"page"),0,0,1000);let mut w=FLIGHT_WHERE.to_owned();let mut args=vec![];add_filter(&mut w,&mut args," AND f.departure_date=?",date);if hub::iata(&o){add_filter(&mut w,&mut args," AND f.origin=?",&o);}if hub::iata(&d){add_filter(&mut w,&mut args," AND f.destination=?",&d);}add_filter(&mut w,&mut args," AND f.airline_code=?",&a);
   let total=row(&db,&format!("SELECT COUNT(*) AS total FROM flights f WHERE {w}"),&args).await?.and_then(|v|v["total"].as_i64()).unwrap_or(0);args.extend([n(limit),n(page*limit)]);let data=rows(&db,&format!("SELECT f.* FROM flights f WHERE {w} ORDER BY f.departure_date,f.departure_at,f.flight_key LIMIT ? OFFSET ?"),&args).await?;
   let mut flights=Vec::new();for f in data{let offers=rows(&db,FLIGHT_OFFERS,&[s(text(&f,"id"))]).await?;flights.push(hub::present_flight(&f,&offers,now));}Response::from_json(&json!({"ok":true,"flights":flights,"page":page,"limit":limit,"total":total,"has_more":(page+1)*limit<total,"generated_at":now_iso()?}))
  },
  "/v1/public/discoveries"|"/v1/public/itineraries"=>{
   let Some((o,d,date))=catalog_query(&q)else{return err(400,"INVALID_QUERY")};
   if path.ends_with("/discoveries"){return Response::from_json(&discoveries(&db,&q,&o,&d,&date).await?);}
   let limit=hub::page_number(param(&q,"limit"),20,1,50);let page=hub::page_number(param(&q,"page"),0,0,1000);let mut w=ITINERARY_WHERE.to_owned();let mut args=vec![];add_filter(&mut w,&mut args," AND origin=?",&o);add_filter(&mut w,&mut args," AND destination=?",&d);add_filter(&mut w,&mut args," AND departure_date=?",&date);
   let total=row(&db,&format!("SELECT count(*) AS total FROM flight_itineraries WHERE {w}"),&args).await?.and_then(|v|v["total"].as_i64()).unwrap_or(0);args.extend([n(limit),n(page*limit)]);let data=rows(&db,&format!("SELECT * FROM flight_itineraries WHERE {w} ORDER BY departure_date,id LIMIT ? OFFSET ?"),&args).await?;let mut itineraries=Vec::new();for v in data{itineraries.push(detail(&db,&v,now).await?);}
   let discoveries=discoveries(&db,&q,&o,&d,&date).await?["discoveries"].as_array().cloned().unwrap_or_default();let mut catalog=itineraries.clone();for v in &mut catalog{v["kind"]=json!("itinerary");}catalog.extend(discoveries.iter().cloned());Response::from_json(&json!({"ok":true,"itineraries":itineraries,"discoveries":discoveries,"catalog":catalog,"page":page,"limit":limit,"total":total,"has_more":(page+1)*limit<total}))
  },
  "/v1/public/price-history"=>{
   let key=param(&q,"flight_key");if !hub::flight_key(key){return err(400,"INVALID_FLIGHT_KEY");}let Some(f)=row(&db,HISTORY_FLIGHT,&[s(key)]).await?else{return err(404,"NOT_FOUND")};let args=[s(text(&f,"id"))];let offers=rows(&db,HISTORY_OFFERS,&args).await?;let observations=rows(&db,HISTORY_OBSERVATIONS,&args).await?;let events=rows(&db,HISTORY_EVENTS,&args).await?;let attempts=rows(&db,HISTORY_ATTEMPTS,&[s(key)]).await?;Response::from_json(&json!({"ok":true,"flight":f,"offers":offers,"observations":observations,"events":events,"attempts":attempts}))
  },
  _=>{
   let encoded=path.strip_prefix("/v1/public/itineraries/").unwrap_or("");let decoded=js_sys::decode_uri_component(encoded).ok().and_then(|v|v.as_string()).unwrap_or_default();let id=&decoded;
   if id.is_empty()||id.len()>128||!id.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b':'|b'.'|b'_'|b'-')){return err(400,"INVALID_ID");}let Some(v)=row(&db,"SELECT * FROM flight_itineraries WHERE id=?",&[s(id)]).await?else{return err(404,"NOT_FOUND")};Response::from_json(&json!({"ok":true,"itinerary":detail(&db,&v,now).await?}))
  }
 }
}
pub async fn dispatch(req:&Request,env:&Env)->Result<Response>{
 let path=req.path();let mut r=match dispatch_inner(req,env,normalized_path(&path)).await{Ok(r)=>r,Err(_)=>err(500,"SERVER_ERROR")?};
 if let Some(origin)=allowed_origin(req)?{let h=r.headers_mut();h.set("access-control-allow-origin",&origin)?;h.set("vary","Origin")?;h.set("access-control-allow-methods","GET,POST,OPTIONS")?;h.set("access-control-allow-headers","Authorization,Content-Type")?;h.set("access-control-max-age","600")?;}Ok(r)
}
