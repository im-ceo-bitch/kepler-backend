//! Deterministic selection and stay planning, not a booking authority.
pub mod booking_share;
pub mod family_projection;
pub mod guest;
pub mod checkout;
use chrono::{DateTime,Days,Duration,FixedOffset,NaiveDate,Timelike};
use serde_json::{json,Value};
fn day(s:&str)->Option<NaiveDate>{NaiveDate::parse_from_str(s,"%Y-%m-%d").ok()}
fn instant(s:&str)->Option<DateTime<FixedOffset>>{DateTime::parse_from_rfc3339(s).ok()}
fn text<'a>(v:&'a Value,k:&str)->&'a str{v[k].as_str().unwrap_or("")}
fn date_part(s:&str)->Option<NaiveDate>{day(s.get(..10)?)}
fn saudi(t:DateTime<FixedOffset>)->DateTime<FixedOffset>{t.with_timezone(&FixedOffset::east_opt(10800).expect("valid timezone"))}
fn local_stamp(t:DateTime<FixedOffset>)->String{saudi(t).format("%Y-%m-%dT%H:%M:00+03:00").to_string()}
fn opposite(city:&str)->&'static str{if city=="Madinah"{"Makkah"}else{"Madinah"}}
fn transfer(airport:&str,city:&str)->i64{match(airport.to_uppercase().as_str(),city){("MED","Madinah")=>40,("JED","Makkah")=>105,_=>300}}
fn split(n:i64,both:bool,policy:&str,m:i64,d:i64)->(i64,i64){if !both||n<=1{return(n,0);}let md=if policy=="hotelFirst"&&n>=4{2.min((n-2).max(1))}else if m+d>1&&d>0{((n as f64*d as f64/(m+d) as f64).round() as i64).clamp(1,n-1)}else{n-((n as f64*0.6).ceil() as i64).clamp(1,n-1)};(n-md,md)}
/// Explicit clock input prevents wall-clock dependence in parity tests.
pub fn stay_plan(input:&Value,today:NaiveDate)->Result<Value,&'static str>{let both=input["includeMadinah"].as_bool().ok_or("INVALID_STAY")?;let m=input["requestedMakkahNights"].as_i64().filter(|n|(0..=90).contains(n)).ok_or("INVALID_STAY")?;let d=input["requestedMadinahNights"].as_i64().filter(|n|(0..=90).contains(n)).ok_or("INVALID_STAY")?;let policy=text(input,"stayPolicy");if !matches!(policy,"balanced"|"hotelFirst"){return Err("INVALID_STAY");}let s=&input["schedule"];let out=&s["outbound"];let back=&s["inbound"];let first=if text(out,"destination").eq_ignore_ascii_case("MED"){"Madinah"}else{"Makkah"};let planned_last=if both{opposite(first)}else{first};let requested=(m+if both{d}else{0}).max(1);
 let ready=instant(text(out,"arrivalAt")).and_then(|t|t.checked_add_signed(Duration::minutes(120+transfer(text(out,"destination"),first))));let leave=instant(text(back,"departureAt")).and_then(|t|t.checked_sub_signed(Duration::minutes(180+transfer(text(back,"origin"),planned_last))));let fallback_start=ready.map(|t|saudi(t).date_naive()).unwrap_or(today);let mut source="requestedNightsFallback";let mut start=fallback_start;let mut end=start.checked_add_days(Days::new(requested as u64)).ok_or("INVALID_STAY")?;let mut total=requested;let mut early=false;let mut accepted_leave=None;
 if let (Some(r),Some(l))=(ready,leave){if l>r{let local=saudi(r);let candidate_early=local.hour()<12;let candidate_start=if candidate_early{local.date_naive().pred_opt().ok_or("INVALID_STAY")?}else{local.date_naive()};let candidate_end=saudi(l).date_naive();let n=(candidate_end-candidate_start).num_days();if (1..=30).contains(&n)&&(n-requested).abs()<=2&&(!both||n>=2){source="verifiedFlightTimes";start=candidate_start;end=candidate_end;total=n;early=candidate_early;accepted_leave=Some(l);}}}
 let (mn,dn)=split(total,both,policy,m,d);let last=if dn>0{opposite(first)}else{first};let (mi,mo,di,do_) = if dn==0{(start,end,None,None)}else if first=="Madinah"{let middle=start.checked_add_days(Days::new(dn as u64)).ok_or("INVALID_STAY")?;(middle,end,Some(start),Some(middle))}else{let middle=start.checked_add_days(Days::new(mn as u64)).ok_or("INVALID_STAY")?;(start,middle,Some(middle),Some(end))};
 Ok(json!({"timezone":"Asia/Riyadh","source":source,"firstCity":first,"lastCity":last,"totalNights":total,"totalDays":total+1,"makkahNights":mn,"madinahNights":dn,"makkahCheckIn":mi.to_string(),"makkahCheckOut":mo.to_string(),"madinahCheckIn":di.map(|x|x.to_string()),"madinahCheckOut":do_.map(|x|x.to_string()),"hotelReadyAt":ready.map(local_stamp),"leaveHotelAt":accepted_leave.map(local_stamp),"earlyArrivalNight":early}))}
pub fn smart_query(q:&Value,today:NaiveDate)->bool{let o=text(q,"origin");let month=text(q,"month");let max=today.checked_add_days(Days::new(365)).map(|x|x.format("%Y-%m").to_string()).unwrap_or_default();o.len()==3&&o.bytes().all(|b|b.is_ascii_uppercase())&&!matches!(o,"JED"|"MED")&&month.len()==7&&day(&format!("{month}-01")).is_some()&&month>=today.format("%Y-%m").to_string().as_str()&&month<=max.as_str()&&matches!(q["durationDays"].as_i64(),Some(3|7|10|14|20|25))&&q["both"].is_boolean()&&matches!(text(q,"firstCity"),"JED"|"MED")}
pub fn smart_route(q:&Value)->(&str,&str){let both=q["both"]==true;let first=text(q,"firstCity");(if both{first}else{"JED"},if both&&first=="JED"{"MED"}else{"JED"})}
/// Published flight ranking only. Does not obtain or price a ticket.
pub fn rank_published(rows:&[Value],q:&Value,today:NaiveDate)->Result<Vec<Value>,&'static str>{if !smart_query(q,today){return Err("INVALID_SMART_REQUEST");}let (out,back)=smart_route(q);let origin=text(q,"origin");let month=text(q,"month");let duration=q["durationDays"].as_i64().unwrap_or(0);let both=q["both"]==true;
 let outbound_ok=|l:&Value|text(l,"origin")==origin&&text(l,"destination")==out&&l["stops"].as_i64()==Some(0)&&text(l,"departure_at").starts_with(month)&&date_part(text(l,"departure_at")).is_some_and(|d|d>=today);
 let return_ok=|l:&Value|text(l,"origin")==back&&text(l,"destination")==origin&&l["stops"].as_i64()==Some(0);
 let mut result=Vec::new();let mut add=|a:&Value,b:&Value,mut pair:Value|{if !outbound_ok(a)||!return_ok(b){return;}let (Some(departure),Some(ret),Some(arrival),Some(arrival_instant),Some(return_instant))=(date_part(text(a,"departure_at")),date_part(text(b,"departure_at")),date_part(text(a,"arrival_at")),instant(text(a,"arrival_at")),instant(text(b,"departure_at")))else{return;};let days=(ret-departure).num_days()+1;let deviation=(days-duration).abs();if deviation>4||(ret-arrival).num_days()<(if both{2}else{1})||return_instant<=arrival_instant{return;}pair["departureDay"]=json!(departure.to_string());pair["returnDay"]=json!(ret.to_string());pair["durationDays"]=json!(days);pair["deviation"]=json!(deviation);result.push(pair);};
 for r in rows{if r["nonstop"]!=true||!outbound_ok(&r["outbound"]){continue;}if !r["inbound"].is_null()&&r["journeyRole"]=="complete"{add(&r["outbound"],&r["inbound"],json!({"completeID":r["id"]}));}else if r["inbound"].is_null()&&r["offerType"]=="one_way"&&r["journeyRole"]=="outbound"{for b in rows.iter().filter(|b|b["nonstop"]==true&&b["inbound"].is_null()&&b["offerType"]=="one_way"&&b["journeyRole"]=="return"){add(&r["outbound"],&b["outbound"],json!({"outboundID":r["id"],"returnID":b["id"]}));}}}
 result.sort_by(|a,b|a["deviation"].as_i64().cmp(&b["deviation"].as_i64()).then_with(||a["departureDay"].as_str().cmp(&b["departureDay"].as_str())).then_with(||a["returnDay"].as_str().cmp(&b["returnDay"].as_str())));result.truncate(8);Ok(result)}
#[cfg(test)]mod tests{use super::*;#[test]fn stay_parity(){let fixtures:Value=serde_json::from_str(include_str!("../../../tests/fixtures/stay-parity.json")).unwrap();for f in fixtures.as_array().unwrap(){assert_eq!(stay_plan(&f["input"],day("2026-12-15").unwrap()).unwrap(),f["expected"],"{}",f["name"]);}}#[test]fn smart_parity(){let fixtures:Value=serde_json::from_str(include_str!("../../../tests/fixtures/smart-parity.json")).unwrap();for f in fixtures.as_array().unwrap(){assert_eq!(Value::Array(rank_published(f["rows"].as_array().unwrap(),&f["query"],day("2026-12-15").unwrap()).unwrap()),f["expected"],"{}",f["name"]);}}}

pub mod care;

pub mod itinerary;

pub mod schedule;
#[cfg(test)]
mod migration_parity {
 use super::*;
 fn fixtures()->Value{serde_json::from_str(include_str!("../../../tests/fixtures/migration-parity.json")).unwrap()}
 #[test]fn care_vectors(){for f in fixtures()["care"].as_array().unwrap(){let actual=care::normalize(&f["input"]).unwrap_or_else(|e|json!({"error":e}));assert_eq!(actual,f["expected"],"{}",f["name"]);}}
 #[test]fn itinerary_vectors(){for f in fixtures()["itinerary"].as_array().unwrap(){let actual=itinerary::build("IUM-2026-ABCDEFG",&f["booking"],f["lang"].as_str().unwrap(),day("2026-12-18").unwrap()).unwrap();assert_eq!(actual,f["expected"],"{}",f["name"]);}}
 #[test]fn schedule_all_minutes(){for (i,f) in fixtures()["schedule"].as_array().unwrap().iter().enumerate(){assert_eq!(json!(schedule::jobs(i as u32/60,i as u32%60)),*f,"minute {i}");}}
}

pub mod quote_flights;

pub mod smart_data;

pub mod booking_control;
