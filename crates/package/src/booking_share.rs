//! Public booking projection ported from package-engine/src/booking-share.ts.
//! The public token is never an ownership grant. No private payload is spread.
use serde_json::{json, Value};
use std::collections::HashSet;

fn text(v: &Value, cap: usize) -> String {
    let s = v.as_str().unwrap_or("").trim_matches(|c: char| c == '\u{feff}' || (c.is_whitespace() && c != '\u{0085}'));
    String::from_utf16_lossy(&s.encode_utf16().take(cap).collect::<Vec<_>>())
}
fn optional(s: String) -> Option<String> { if s.is_empty() { None } else { Some(s) } }
fn name(v: &Value) -> Option<String> { optional(text(v,100)) }
fn airport(v: &Value) -> Option<String> { let s=text(v,130); (s.len()==3 && s.bytes().all(|b| b.is_ascii_uppercase())).then_some(s) }
fn flight_number(v:&Value) -> Option<String> {
    let joined;
    let v=if let Some(a)=v.as_array(){joined=Value::String(a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" · ")); &joined}else{v};
    let s=text(v,80); ((2..=80).contains(&s.encode_utf16().count()) && s.chars().all(|c|c.is_ascii_alphanumeric()||matches!(c,' '|'.'|'·'|'-'))).then_some(s)
}
fn date(v:&Value)->Option<&str>{let s=v.as_str()?;let b=s.as_bytes();if b.len()<10||b[4]!=b'-'||b[7]!=b'-'||!b[..4].iter().chain(&b[5..7]).chain(&b[8..10]).all(|x|x.is_ascii_digit()){return None;}if b.len()==10||(b.len()>11&&b[10]==b'T'&&b[11..].iter().all(|x|x.is_ascii_digit()||matches!(*x,b':'|b'.'|b'Z'|b'+'|b'-'))){Some(s)}else{None}}
fn nights(v:&Value)->Option<u64>{let n=v.as_f64()?;(n>=0.0&&n<=100.0&&n.fract()==0.0).then_some(n as u64)}
fn truthy(v:&Value)->bool{match v{Value::Null=>false,Value::Bool(b)=>*b,Value::String(s)=>!s.is_empty(),Value::Number(n)=>n.as_f64().is_some_and(|n|n!=0.0),_=>true}}
fn or<'a>(v:&[&'a Value])->&'a Value{v.iter().copied().find(|v|truthy(v)).unwrap_or(&Value::Null)}
fn coalesce<'a>(a:&'a Value,b:&'a Value)->&'a Value{if a.is_null(){b}else{a}}
fn booking(v:&Value)->&Value{coalesce(&v["booking"],v)}
pub fn status(s:&str)->&str{match s{"new"|"pending"|"requested"|"checking"=>"availability_check","availability_confirmed"|"awaiting_payment"|"pending_payment"=>"payment_pending","paid"|"confirmed"|"paid_confirmed"|"payment_confirmed"=>"booking_confirmed","documents_ready"|"ready"=>"ready_to_travel","traveling"=>"in_trip","availability_check"|"payment_pending"|"booking_confirmed"|"ready_to_travel"|"in_trip"|"completed"|"cancelled"=>s,_=>"unknown"}}
fn visa_type(v:&Value)->Option<&'static str>{match text(v,40).to_lowercase().replace([' ','-'],"_").as_str(){"tourist_multiple"|"multiple_entry_tourist"|"tourist_multivisa"=>Some("tourist_multiple"),"tourist"|"tourism"|"evisa"=>Some("tourist"),"umrah"|"umra"=>Some("umrah"),_=>None}}
fn leg(v:&Value)->Value{json!({"airline":name(&v["airline"]),"number":flight_number(coalesce(&v["flightNumbers"],&v["flightNumber"])),"origin":airport(&v["origin"]),"destination":airport(&v["destination"]),"departureAt":date(&v["departureAt"]),"arrivalAt":date(&v["arrivalAt"])})}
pub fn project(row:&Value)->Value{
    let parsed:Value=serde_json::from_str(row["payload_json"].as_str().unwrap_or("")).unwrap_or(Value::Null);
    let b=booking(&parsed);let input=&b["input"];let stay=&b["stay"];let h=&b["hotelNames"];let trace=&b["generatorTrace"];let route=&b["route"];let selection=&b["selection"];let legacy=&b["selectionDetails"];let c=&b["customization"];
    let mut hotels=Vec::new();
    for (city,city_hotel,legacy_key) in [("makkah","makkahHotel","hotelSelection"),("madinah","madinahHotel","madinahHotelSelection")] {
        let nm=name(or(&[&h[city],&b[legacy_key]["hotelName"],&trace[city_hotel]["hotelName"],&legacy[city_hotel]["name"]]));
        let n=nights(&stay[format!("{city}Nights").as_str()]);
        if nm.is_some()&&n!=Some(0){hotels.push(json!({"city":city,"name":nm,"room":name(&trace[city_hotel]["roomName"]),"checkin":date(&stay[format!("{city}CheckIn").as_str()]),"checkout":date(&stay[format!("{city}CheckOut").as_str()]),"nights":n,"hotelId":name(&selection[format!("{city}HotelId").as_str()])}));}
    }
    let raw=text(or(&[&row["status"],&b["status"]]),50).to_lowercase();
    json!({"schemaVersion":1,"status":status(&raw),"dates":{"start":date(&input["startDate"]),"end":date(&input["endDate"])},"route":{"origin":airport(coalesce(&route["originCode"],&input["originCode"])),"arrival":airport(&route["outboundDestination"]),"returnOrigin":airport(&route["returnOrigin"])},"hotels":hotels,"flights":{"outbound":leg(&trace["outbound"]),"inbound":leg(&trace["inbound"])},"services":{"guide":c["accompaniment"]==true,"makkahZiyarat":c["ziyaratMakkah"]==true,"madinahZiyarat":c["ziyaratMadinah"]==true,"meals":c["meals"]==true,"esim":c["esim"]==true},"documents":{"visa":{"status":"not_confirmed","type":null,"generalRulesOnly":true},"flightTickets":{"status":"not_confirmed"}},"permissions":{"viewer":true,"canManage":false,"canPay":false,"canEdit":false,"canViewDocuments":false}})
}
fn ordinal(s:&str)->bool{!s.is_empty()&&matches!(s.as_bytes()[0],b'1'..=b'9')&&s.bytes().all(|b|b.is_ascii_digit())}
fn valid_slot(kind:&str,s:&str)->bool{if kind=="visa"{s.strip_prefix("visa:").is_some_and(ordinal)}else{ s.strip_prefix("ticket:outbound:").or_else(||s.strip_prefix("ticket:inbound:")).is_some_and(ordinal)}}
pub fn operations(trip:&mut Value,row:&Value,operation:Option<&Value>,flights:&[Value],docs:&[Value],count:u64){
    if let Some(op)=operation.filter(|v|truthy(&v["status"])){trip["status"]=json!(status(&text(&op["status"],50).to_lowercase()));}
    for f in flights.iter().filter(|v|truthy(&v["verified_at"])){
        let key=match f["direction"].as_str(){Some("outbound")=>"outbound",Some("return")=>"inbound",_=>continue};let l=&mut trip["flights"][key];
        for (k,v) in [("airline",name(&f["airline_name"])),("number",flight_number(&f["flight_number"])),("origin",airport(&f["departure_airport_iata"])),("destination",airport(&f["arrival_airport_iata"])),("departureAt",date(&f["scheduled_departure_local"]).map(str::to_owned)),("arrivalAt",date(&f["scheduled_arrival_local"]).map(str::to_owned))]{if let Some(v)=v{l[k]=json!(v);}}
    }
    let mut published=HashSet::new();
    for d in docs.iter().filter(|d|d["state"]=="published"){let slots:Value=serde_json::from_str(d["slots"].as_str().unwrap_or("")).unwrap_or(Value::Null);if let Some(a)=slots.as_array(){for s in a.iter().filter_map(Value::as_str){if valid_slot(d["kind"].as_str().unwrap_or(""),s){published.insert(s.to_owned());}}}}
    let valid=(1..=60).contains(&count);let visa=valid&&(1..=count).all(|i|published.contains(&format!("visa:{i}")));let tickets=valid&&(1..=count).all(|i|["outbound","inbound"].iter().all(|d|published.contains(&format!("ticket:{d}:{i}"))));
    let parsed:Value=serde_json::from_str(row["payload_json"].as_str().unwrap_or("")).unwrap_or(Value::Null);let b=booking(&parsed);
    trip["documents"]["visa"]["status"]=json!(if visa{"ready"}else{"not_confirmed"});trip["documents"]["visa"]["type"]=json!(if visa{visa_type(coalesce(&b["documents"]["visa"]["type"],&b["visaType"]))}else{None});trip["documents"]["flightTickets"]["status"]=json!(if tickets{"ready"}else{"not_confirmed"});
}
#[cfg(test)] mod tests {use super::*;#[test]fn original_projection(){let v:Value=serde_json::from_str(include_str!("../../../tests/fixtures/booking-share-parity.json")).unwrap();for f in v.as_array().unwrap(){let mut trip=project(&f["row"]);if let Some(count)=f["count"].as_u64(){operations(&mut trip,&f["row"],Some(&f["operation"]),f["flights"].as_array().unwrap(),f["docs"].as_array().unwrap(),count);}assert_eq!(trip,f["expected"],"{}",f["name"]);}} #[test]fn ledger(){let row=json!({"status":"paid","payload_json":"{\"visaType\":\"umrah\"}"});let mut t=project(&row);let d=json!([{"kind":"visa","state":"published","slots":"[\"visa:1\"]"},{"kind":"ticket","state":"published","slots":"[\"ticket:inbound:1\",\"ticket:outbound:1\"]"}]);operations(&mut t,&row,None,&[],d.as_array().unwrap(),2);assert_eq!(t["documents"]["visa"]["status"],"not_confirmed");operations(&mut t,&row,None,&[],d.as_array().unwrap(),1);assert_eq!(t["documents"]["visa"]["type"],"umrah");assert_eq!(t["documents"]["flightTickets"]["status"],"ready");}}
