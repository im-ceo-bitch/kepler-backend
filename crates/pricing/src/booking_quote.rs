//! Original sealed booking and saved-package contract. Never return supplier
//! inputs or decrypted snapshots from an HTTP response.
use chrono::{DateTime, FixedOffset};
use serde_json::{json, Value};

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Null => Some(0.),
        Value::Bool(b) => Some(if *b { 1. } else { 0. }),
        Value::String(s) if s.trim().is_empty() => Some(0.),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => v.as_f64(),
    }.filter(|n| n.is_finite())
}
fn text(v: &Value) -> &str { v.as_str().unwrap_or("") }
fn number_or(v: &Value, default: f64) -> Option<f64> { if v.is_null() {Some(default)} else {num(v)} }
fn truth(v:&Value)->bool{match v{Value::Null=>false,Value::Bool(b)=>*b,Value::Number(n)=>n.as_f64().is_some_and(|n|n!=0.),Value::String(s)=>!s.is_empty(),_=>true}}
fn equal_money(a:Option<&Value>, b:Option<&Value>)->bool {
    a.and_then(num).zip(b.and_then(num)).is_some_and(|(a,b)|(a-b).abs()<=0.011)
}
pub fn assert_booking(booking:&Value,snapshot:&Value)->Result<(),&'static str>{
    if snapshot["bookingAllowed"]==false {return Err("SANDBOX_QUOTE_NOT_BOOKABLE")}
    if truth(&snapshot["roomPolicy"]["requiresAdultException"]) {return Err("BOOKING_QUOTE_ADULT_OCCUPANCY_REQUIRED")}
    if !equal_money(booking.get("totalUsd"),snapshot["totals"].get("publicTotalUsd")) {return Err("BOOKING_QUOTE_TOTAL_MISMATCH")}
    if !equal_money(booking.get("perPilgrimUsd"),snapshot["totals"].get("publicPricePerPilgrimUsd")) {return Err("BOOKING_QUOTE_PER_PERSON_MISMATCH")}
    let tier=if booking["planId"].is_null(){&booking["input"]["preferredPlan"]}else{&booking["planId"]};
    if text(tier)!=text(&snapshot["context"]["tier"]) || text(tier).is_empty(){return Err("BOOKING_QUOTE_TIER_MISMATCH")}
    for key in ["adults","children","infants","rooms"] {
        if number_or(&booking["input"]["travelers"][key],-1.)!=snapshot["context"]["travelers"].get(key).and_then(num) {return Err("BOOKING_QUOTE_TRAVELERS_MISMATCH")}
    }
    let pricing=&snapshot["selectedPricingInputs"];let selection=&booking["selection"];
    if text(&selection["makkahHotelId"])!=text(&pricing["makkahHotel"]["hotelId"])||text(&pricing["makkahHotel"]["hotelId"]).is_empty(){return Err("BOOKING_QUOTE_MAKKAH_HOTEL_MISMATCH")}
    if text(&selection["madinahHotelId"])!=text(&pricing["madinahHotel"]["hotelId"]){return Err("BOOKING_QUOTE_MADINAH_HOTEL_MISMATCH")}
    if number_or(&booking["stay"]["makkahNights"],-1.)!=pricing["makkahHotel"].get("nights").and_then(num){return Err("BOOKING_QUOTE_MAKKAH_NIGHTS_MISMATCH")}
    if number_or(&booking["stay"]["madinahNights"],0.)!=number_or(&pricing["madinahHotel"]["nights"],0.){return Err("BOOKING_QUOTE_MADINAH_NIGHTS_MISMATCH")}
    let id=text(&booking["generatorTrace"]["quoteId"]);
    if !id.is_empty()&&id!=text(&snapshot["quoteId"]){return Err("BOOKING_QUOTE_ID_MISMATCH")}
    Ok(())
}
fn zone(airport:&str)->Option<FixedOffset>{
    let h=match airport{"TAS"|"FEG"|"NMA"|"AZN"|"SKD"|"BHK"|"KSQ"|"TMJ"|"UGC"|"NCU"=>5,"JED"|"MED"|"RUH"|"DMM"=>3,_=>return None};FixedOffset::east_opt(h*3600)
}
pub fn airport_day(timestamp:&str,airport:&str)->Option<String>{
    let t=DateTime::parse_from_rfc3339(timestamp).ok()?;
    Some(match zone(airport){Some(z)=>t.with_timezone(&z).date_naive(),None=>t.date_naive()}.to_string())
}
fn matches_leg(actual:&Value,expected:&Value,verified:&Value)->bool{
    if !expected.is_object()||!actual.is_object()||actual["origin"]!=expected["origin"]||actual["destination"]!=expected["destination"] {return false}
    if verified.is_object(){
        if verified["origin"]!=expected["origin"]||verified["destination"]!=expected["destination"]{return false}
        if let (Ok(v),Ok(a))=(DateTime::parse_from_rfc3339(text(&verified["departureAt"])),DateTime::parse_from_rfc3339(text(&actual["departureAt"]))){return (a-v).num_milliseconds().abs()<=60000}
    }
    let departure=text(&actual["departureAt"]);let day=text(&expected["departureDate"]);
    departure.get(..10)==Some(day)|| (zone(text(&expected["origin"])).is_some() && airport_day(departure,text(&expected["origin"])).as_deref()==Some(day))
}
/// Caller must revalidate a persisted room exception against the current DB.
pub fn verify_booking(booking:&Value,snapshot:&Value,approved:bool)->Result<Value,&'static str>{
    assert_booking(booking,snapshot)?;
    let t=&snapshot["context"]["travelers"];
    let adults=t["adults"].as_u64().ok_or("BOOKING_QUOTE_TRAVELERS_MISMATCH")?;
    let rooms=t["rooms"].as_u64().filter(|n|*n>0).ok_or("BOOKING_QUOTE_TRAVELERS_MISMATCH")?;
    if adults>rooms.saturating_mul(5)&&(!approved||!snapshot["roomApproval"].is_object()){return Err("BOOKING_QUOTE_ADULT_OCCUPANCY_REQUIRED")}
    let id=text(&snapshot["quoteId"]);let trace=&booking["generatorTrace"];
    if id.is_empty()||text(&trace["quoteId"])!=id{return Err("BOOKING_QUOTE_ID_MISMATCH")}
    if snapshot["context"]["includeMadinah"].as_bool()!=Some(truth(&booking["input"]["includeMadinah"])){return Err("BOOKING_QUOTE_SCOPE_MISMATCH")}
    let contract=&snapshot["bookingContract"];
    let legs=contract["legs"].as_array().filter(|v|(1..=2).contains(&v.len())).ok_or("BOOKING_QUOTE_REFRESH_REQUIRED")?;
    if !matches_leg(&trace["outbound"],&legs[0],&contract["schedule"]["outbound"]) || (legs.len()==2&&!matches_leg(&trace["inbound"],&legs[1],&contract["schedule"]["inbound"])) {return Err("BOOKING_QUOTE_FLIGHT_MISMATCH")}
    let route=&booking["route"];
    if route["originCode"]!=legs[0]["origin"]||route["outboundDestination"]!=legs[0]["destination"]||(legs.len()==2&&route["returnOrigin"]!=legs[1]["origin"]){return Err("BOOKING_QUOTE_ROUTE_MISMATCH")}
    for (k,city) in [("makkahRoomId","makkahHotel"),("madinahRoomId","madinahHotel")] {
        if truth(&contract[k]) && trace[city]["roomId"]!=contract[k]{return Err("BOOKING_QUOTE_ROOM_MISMATCH")}
    }
    let mut verified=json!({"quoteId":id,"totalUsd":snapshot["totals"]["publicTotalUsd"],"perPilgrimUsd":snapshot["totals"]["publicPricePerPilgrimUsd"]});
    if truth(&snapshot["tripSummary"]){verified["tripSummary"]=snapshot["tripSummary"].clone()}
    Ok(verified)
}
pub fn report_for_snapshot(snapshot:&Value)->Option<Value>{
    let t=&snapshot["context"]["travelers"];let n=t["adults"].as_u64()?.checked_add(t["children"].as_u64()?)?.checked_add(t["infants"].as_u64()?)?;
    let totals=&snapshot["totals"];
    super::trip_summary(snapshot["components"].as_array()?,totals["publicTotalUsd"].as_f64()?,n,totals["paymentFeeAmountUsd"].as_f64(),totals["roundingDifferenceUsd"].as_f64().unwrap_or(0.),&snapshot["tripSummaryAddOns"])
}
/// JSON number lexical form and object key order are irrelevant after decoding.
fn equivalent(a:&Value,b:&Value)->bool{match(a,b){(Value::Number(x),Value::Number(y))=>x.as_f64()==y.as_f64(),(Value::Array(x),Value::Array(y))=>x.len()==y.len()&&x.iter().zip(y).all(|(a,b)|equivalent(a,b)),(Value::Object(x),Value::Object(y))=>x.len()==y.len()&&x.iter().all(|(k,v)|y.get(k).is_some_and(|w|equivalent(v,w))),_=>a==b}}
pub fn verify_saved(booking:&Value,snapshot:&Value,approved:bool)->Result<Value,&'static str>{
    let verified=verify_booking(booking,snapshot,approved)?;
    let report=report_for_snapshot(snapshot).ok_or("BOOKING_QUOTE_REFRESH_REQUIRED")?;
    if verified["tripSummary"].is_null()||!equivalent(&report["client"],&verified["tripSummary"]){return Err("BOOKING_QUOTE_REFRESH_REQUIRED")}
    Ok(json!({"verified":verified,"report":report}))
}
/// Original condition: an approved exception applies only to the identical
/// party, reservations, dates, production tariff and valid prebook identifiers.
pub fn room_approval_matches(saved:&Value,request:&Value,travelers:&Value,rooms:&[Value])->bool{
    let t=&saved["input"]["travelers"];let stay=&saved["stay"];let sel=&saved["selection"];
    let (Some(adults),Some(n))=(travelers["adults"].as_u64(),travelers["rooms"].as_u64())else{return false};
    if n==0||adults<=n.saturating_mul(5)||!t.is_object()||!stay.is_object()||!sel.is_object()||request["adults"].as_u64()!=Some(adults)||request["rooms"].as_u64()!=Some(n){return false}
    if ["adults","children","infants"].iter().any(|k|t[*k].as_u64()!=travelers[*k].as_u64()||t[*k].as_u64().is_none()){return false}
    let both=truth(&saved["input"]["includeMadinah"]);if rooms.len() as u64!=n.saturating_mul(if both{2}else{1}){return false}
    rooms.iter().all(|r|r["tariffSource"]=="production"&&truth(&r["prebookId"])&&match text(&r["city"]){
        "makkah"=>r["hotelId"]==sel["makkahHotelId"]&&r["checkin"]==stay["makkahCheckIn"]&&r["checkout"]==stay["makkahCheckOut"],
        "madinah"=>both&&r["hotelId"]==sel["madinahHotelId"]&&r["checkin"]==stay["madinahCheckIn"]&&r["checkout"]==stay["madinahCheckOut"],_=>false})
}

#[cfg(test)]
mod parity {
 use super::*;
 fn fixtures()->Value{serde_json::from_str(include_str!("../../../tests/fixtures/quote-contract-parity.json")).unwrap()}
 #[test]fn contract_oracle(){
  for f in fixtures()["booking"].as_array().unwrap(){
   let approved=f["approved"]==true;
   let verified=verify_booking(&f["booking"],&f["snapshot"],approved).unwrap_or_else(|e|json!({"error":e}));
   let saved=verify_saved(&f["booking"],&f["snapshot"],approved).unwrap_or_else(|e|json!({"error":e}));
   assert!(equivalent(&verified,&f["verified"]),"{} verified: {}",f["name"],verified);
   assert!(equivalent(&saved,&f["saved"]),"{} saved: {}",f["name"],saved);
  }
 }
 #[test]fn room_approval_oracle(){for f in fixtures()["approvals"].as_array().unwrap(){assert_eq!(room_approval_matches(&f["saved"],&f["request"],&f["travelers"],f["rooms"].as_array().unwrap()),f["expected"].as_bool().unwrap(),"{}",f["name"]);}}
}
