//! FlightHubWorker core.js / itineraries.js public catalog projections.
use serde_json::{json,Value};
use super::instant;

fn truthy(v:&Value)->bool{match v{Value::Null=>false,Value::Bool(b)=>*b,Value::String(s)=>!s.is_empty(),Value::Number(n)=>n.as_f64().is_some_and(|n|n!=0.0),_=>true}}
fn or_null(v:&Value)->Value{if truthy(v){v.clone()}else{Value::Null}}
fn date(v:&Value)->Option<i64>{let s=v.as_str()?;instant(s).or_else(||chrono::NaiveDateTime::parse_from_str(&s.replacen(' ',"T",1),"%Y-%m-%dT%H:%M:%S%.f").ok().map(|d|d.and_utc().timestamp_millis())).or_else(||super::day(s).map(|d|d.and_hms_opt(0,0,0).unwrap().and_utc().timestamp_millis()))}
pub fn fresh(offer:&Value,now:i64)->bool{
 let Some(checked)=date(&offer["checked_at"])else{return false};
 if checked>now.saturating_add(300_000)||date(&offer["expires_at"]).is_some_and(|t|t<=now)||offer["provider"]=="legacy_import"{return false;}
 let hours=if offer["provider"]=="ignav"{4}else{24};checked>=now.saturating_sub(hours*3_600_000)
}
pub fn presentation_status(row:&Value,segments:&[Value])->&'static str{
 if segments.is_empty()||row["segment_count"].as_u64()!=Some(segments.len() as u64){return "needs_confirmation";}
 if segments.first().unwrap()["origin"]!=row["origin"]||segments.last().unwrap()["destination"]!=row["destination"]{return "needs_confirmation";}
 let mut previous:Option<&Value>=None;
 for s in segments{
  if ["departure_at","arrival_at","flight_number","origin","destination"].iter().any(|k|!truthy(&s[*k])){return "needs_confirmation";}
  let (Some(dep),Some(arr))=(date(&s["departure_at"]),date(&s["arrival_at"]))else{return "needs_confirmation"};
  if arr<=dep{return "needs_confirmation";}
  if let Some(p)=previous{if p["destination"]!=s["origin"]||date(&p["arrival_at"]).is_none_or(|t|dep<=t){return "needs_confirmation";}}
  previous=Some(s);
 }
 "complete"
}
pub fn present_itinerary(row:&Value,segments:&[Value],offers:&[Value],bundles:&[Value],now:i64)->Value{
 let seg=segments.iter().map(|s|json!({"order":s["segment_order"],"airline_code":s["airline_code"],"flight_number":s["flight_number"],"operating_carrier":or_null(&s["operating_carrier"]),"origin":s["origin"],"destination":s["destination"],"departure_at":s["departure_at"],"arrival_at":s["arrival_at"],"transfer_type":if truthy(&s["transfer_type"]){s["transfer_type"].clone()}else{json!("unknown")}})).collect::<Vec<_>>();
 let mut out=Vec::new();for o in offers{let mut o=o.clone();o["fresh"]=json!(fresh(&o,now));out.push(o);}
 for b in bundles{let mut b=b.clone();b["fresh"]=json!(fresh(&b,now));b["offer_type"]=json!("whole_itinerary");for k in ["baggage_checked_kg","baggage_cabin_kg","seats_left","source_url"]{b[k]=Value::Null;}out.push(b);}
 json!({"id":row["id"],"origin":row["origin"],"destination":row["destination"],"departure_date":row["departure_date"],"stop_count":row["stop_count"],"segment_count":row["segment_count"],"detail_status":presentation_status(row,segments),"segments":seg,"offers":out})
}
pub fn present_discovery(v:&Value)->Value{
 let d:Value=serde_json::from_str(v["details_json"].as_str().unwrap_or("{}")).unwrap_or(Value::Null);
 json!({"id":v["discovery_key"],"kind":"discovery","origin":v["origin"],"destination":v["destination"],"departure_date":v["departure_date"],"stop_count":v["transfer_count"],"segment_count":null,"detail_status":"needs_confirmation","airline_code":or_null(&d["airline"]),"flight_number":or_null(&d["flight_number"]),"departure_at":or_null(&d["departure_at"]),"arrival_at":null,"duration_minutes":or_null(&d["duration_minutes"]),"source":"aviasales_data","source_link":or_null(&d["source_link"]),"indicative_price_minor":v["raw_price_minor"],"currency":v["currency"],"observed_at":v["observed_at"],"expires_at":v["expires_at"],"price_status":"cached_not_confirmed","offers":[],"segments":[]})
}
pub fn present_flight(v:&Value,offers:&[Value],now:i64)->Value{
 let offers=offers.iter().map(|o|{let mut o=o.clone();o["fresh"]=json!(fresh(&o,now));o}).collect::<Vec<_>>();
 json!({"flight_key":v["flight_key"],"airline_code":v["airline_code"],"flight_number":v["flight_number"],"origin":v["origin"],"destination":v["destination"],"departure_date":v["departure_date"],"departure_at":v["departure_at"],"arrival_at":v["arrival_at"],"schedule_source":v["schedule_source"],"operational_status":v["operational_status"],"offers":offers})
}
pub fn source_status(name:&str,ingest:bool,search:Option<bool>,last:&Value,recent:&Value,tracked:Value,now:i64)->Value{
 let live=search.is_some();let configured=search.unwrap_or(ingest);
 let status=last["status"].as_str().unwrap_or("");let elapsed=date(&last["checked_at"]).map(|t|now.saturating_sub(t));
 let issue=if !configured{Some(if live{"SOURCE_API_KEY_MISSING"}else{"BOT_INGEST_TOKEN_MISSING"})}else if last.is_null()&&recent.is_null(){Some("NEVER_REPORTED")}else if status=="started"&&elapsed.is_some_and(|ms|ms>50*60_000){Some("RUN_STALLED")}else if !live&&elapsed.is_some_and(|ms|ms>26*3_600_000){Some("RUN_OVERDUE")}else if status=="no_verified_fares"{Some("NO_VERIFIED_FARES")}else if matches!(status,"failed"|"blocked"|"site_changed"){Some("BOT_RUN_FAILED")}else if matches!(recent["status"].as_str(),Some("failed"|"throttled")){Some("SEARCH_FAILED")}else{None};
 json!({"name":name,"configured":configured,"ingest_configured":ingest,"search_configured":search,"issue":issue,"tracked_flights":tracked,"last_run":last,"last_search":recent})
}
pub fn date_shape(s:&str)->bool{let b=s.as_bytes();b.len()==10&&b.iter().enumerate().all(|(i,x)|if i==4||i==7{*x==b'-'}else{x.is_ascii_digit()})}
pub fn iata(s:&str)->bool{s.len()==3&&s.bytes().all(|b|b.is_ascii_uppercase())}
pub fn airline(s:&str)->bool{s.len()==2&&s.bytes().all(|b|b.is_ascii_uppercase()||b.is_ascii_digit())}
pub fn flight_key(s:&str)->bool{if s.len()>170{return false;}let parts=s.split('|').collect::<Vec<_>>();parts.len()==5&&airline(parts[0])&&!parts[1].is_empty()&&parts[1].bytes().all(|b|b.is_ascii_uppercase()||b.is_ascii_digit())&&iata(parts[2])&&iata(parts[3])&&date_shape(parts[4])}
/// JS parseInt(...,10) default and clamping for the original public pagination.
pub fn page_number(s:&str,default:i64,min:i64,max:i64)->i64{let s=s.trim_start();let (neg,body)=if let Some(v)=s.strip_prefix('-'){(true,v)}else{(false,s.strip_prefix('+').unwrap_or(s))};let digits:String=body.chars().take_while(char::is_ascii_digit).collect();let value=if digits.is_empty(){default}else{let n=digits.parse::<i64>().unwrap_or(i64::MAX);let n=if neg{-n}else{n};if n==0{default}else{n}};value.clamp(min,max)}
/// Discovery pagination used Number(), not parseInt; noninteger values are invalid in SQLite LIMIT.
pub fn discovery_number(s:&str,default:i64,min:i64,max:i64)->Option<i64>{let s=s.trim();let n=if s.is_empty(){0.0}else{s.parse::<f64>().unwrap_or(f64::NAN)};let n=if n==0.0||n.is_nan(){default as f64}else{n};let n=n.clamp(min as f64,max as f64);(n.fract()==0.0).then_some(n as i64)}

#[cfg(test)]mod tests{
 use super::*;
 #[test]fn freshness(){let now=datetime_for_test();let mut o=json!({"provider":"ignav","checked_at":"2026-12-16T08:00:00Z"});assert!(fresh(&o,now));o["checked_at"]=json!("2026-12-16T07:59:59Z");assert!(!fresh(&o,now));o["provider"]=json!("centrum");assert!(fresh(&o,now));o["expires_at"]=json!("2026-12-16T12:00:00Z");assert!(!fresh(&o,now));o["expires_at"]=Value::Null;o["provider"]=json!("legacy_import");assert!(!fresh(&o,now));}
 fn datetime_for_test()->i64{instant("2026-12-16T12:00:00Z").unwrap()}
 #[test]fn segments(){let row=json!({"origin":"TAS","destination":"JED","segment_count":2});let mut s=vec![json!({"origin":"TAS","destination":"DOH","flight_number":"HY1","departure_at":"2026-12-16T01:00:00Z","arrival_at":"2026-12-16T03:00:00Z"}),json!({"origin":"DOH","destination":"JED","flight_number":"QR1","departure_at":"2026-12-16T04:00:00Z","arrival_at":"2026-12-16T06:00:00Z"})];assert_eq!(presentation_status(&row,&s),"complete");s[1]["departure_at"]=json!("2026-12-16T03:00:00Z");assert_eq!(presentation_status(&row,&s),"needs_confirmation");}
 #[test]fn hints_never_offers(){let d=present_discovery(&json!({"discovery_key":"x","raw_price_minor":100,"details_json":"{\"airline\":\"HY\",\"duration_minutes\":0}"}));assert_eq!(d["kind"],"discovery");assert_eq!(d["airline_code"],"HY");assert_eq!(d["offers"],json!([]));assert_eq!(d["duration_minutes"],Value::Null);}
 #[test]fn pagination(){assert_eq!(page_number("2.5",20,1,50),2);assert_eq!(page_number("0",20,1,50),20);assert_eq!(page_number("-3",20,1,50),1);assert_eq!(page_number("10000",20,1,50),50);assert_eq!(discovery_number("2.5",20,1,50),None);}
}
