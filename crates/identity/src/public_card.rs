//! Narrow public projection of legacy public-identity.ts. Never serialize a raw booking.
use serde_json::{json, Value};
fn clean(v:&Value,max:usize)->String{
    let raw=match v{Value::Null=>String::new(),Value::String(s)=>s.clone(),Value::Object(_)=>"[object Object]".into(),Value::Array(a)=>a.iter().map(|x|clean(x,usize::MAX)).collect::<Vec<_>>().join(","),_=>v.to_string()};
    let mut n=0;raw.trim().chars().take_while(|c|{n+=c.len_utf16();n<=max}).collect()
}
fn first(values:&[(&Value,usize)])->Option<String>{values.iter().map(|(v,n)|clean(v,*n)).find(|s|!s.is_empty())}
fn display_number(v:&Value)->Option<String>{
    let n=v.as_f64().or_else(||v.as_str()?.trim().parse::<f64>().ok())?;
    if !n.is_finite()||n<=0.0{return None;}Some(format!("#{:0>4}",format!("{:.0}",n.trunc())))
}
pub fn trip(row:&Value,payload:&Value)->Value{
    let source=if payload["booking"].as_object().is_some_and(|v|!v.is_empty()){&payload["booking"]}else{payload};
    let input=&source["input"];let route=&source["route"];let hotels=&source["hotelNames"];let trace=&source["generatorTrace"];
    let out=&trace["outbound"];let inbound=&trace["inbound"];let legacy=&source["selectionDetails"];let flight=&legacy["flight"];
    let airline=first(&[(&out["airline"],120),(&flight["airline"],120),(&source["flight"],180)]);
    let origin=first(&[(&out["origin"],12),(&flight["outboundOrigin"],12),(&route["originCode"],12),(&input["originCode"],12)]);
    let destination=first(&[(&out["destination"],12),(&flight["outboundDestination"],12),(&route["outboundDestination"],12),(&input["arrivalAirportCode"],12)]);
    let return_origin=first(&[(&inbound["origin"],12),(&flight["returnOrigin"],12),(&route["returnOrigin"],12)]);
    let return_destination=first(&[(&inbound["destination"],12),(&flight["returnDestination"],12)]).or_else(||origin.clone());
    let raw=clean(&row["status"],60).to_lowercase();let status=match raw.as_str(){""|"new"|"availability_check"=>"availability_check","paid"|"booking_confirmed"=>"booking_confirmed","documents_ready"|"ready_to_travel"=>"ready_to_travel",other=>other};
    let updated=first(&[(&row["updated_at"],80)]);let completed=if status=="completed"{updated.clone()}else{None};
    let summary=first(&[(&source["flight"],180)]).or_else(||airline.clone());
    json!({"bookingID":clean(&row["booking_id"],100),"bookingDisplayNumber":display_number(&row["booking_number"]),"status":status,
      "startDate":first(&[(&row["start_date"],40),(&input["startDate"],40)]),"endDate":first(&[(&row["end_date"],40),(&input["endDate"],40)]),"updatedAt":updated,"completedAt":completed,
      "route":{"origin":origin,"destination":destination,"returnOrigin":return_origin,"returnDestination":return_destination},
      "flight":{"airline":airline,"summary":summary,"outboundAt":first(&[(&out["departureAt"],40),(&flight["outboundDepartureAt"],40),(&flight["outboundDepartureTime"],40)]),"outboundArrivalAt":first(&[(&out["arrivalAt"],40),(&flight["outboundArrivalAt"],40),(&flight["outboundArrivalTime"],40)]),"inboundAt":first(&[(&inbound["departureAt"],40),(&flight["returnDepartureAt"],40),(&flight["returnDepartureTime"],40)]),"inboundArrivalAt":first(&[(&inbound["arrivalAt"],40),(&flight["returnArrivalAt"],40),(&flight["returnArrivalTime"],40)])},
      "hotels":{"makkah":first(&[(&hotels["makkah"],180),(&source["hotelSelection"]["hotelName"],180),(&trace["makkahHotel"]["hotelName"],180),(&legacy["makkahHotel"]["name"],180)]),"madinah":first(&[(&hotels["madinah"],180),(&source["madinahHotelSelection"]["hotelName"],180),(&trace["madinahHotel"]["hotelName"],180),(&legacy["madinahHotel"]["name"],180)])}})
}
pub fn identity(p:&Value,id:u64)->Value{
    let name=first(&[(&p["display_name"],240)]).unwrap_or_else(||{
        let name=[clean(&p["first_name"],120),clean(&p["last_name"],120)].into_iter().filter(|s|!s.is_empty()).collect::<Vec<_>>().join(" ");if name.is_empty(){"Iumrah Pilgrim".into()}else{name}
    });json!({"iumrahID":format!("{id:08}"),"displayName":name,"verified":true})
}
#[cfg(test)]mod tests{
use super::*;
#[test]fn legacy_fallback(){let p=json!({"booking":{"input":{"originCode":"TAS","arrivalAirportCode":"JED","startDate":"2026-01-01"},"selectionDetails":{"flight":{"airline":"Airline","returnOrigin":"MED","outboundDepartureTime":"10:00"},"makkahHotel":{"name":"Hotel"}},"secret":"private"}});let t=trip(&json!({"booking_id":"b","booking_number":7,"status":"paid"}),&p);assert_eq!(t["bookingDisplayNumber"],"#0007");assert_eq!(t["status"],"booking_confirmed");assert_eq!(t["route"]["returnDestination"],"TAS");assert_eq!(t["flight"]["outboundAt"],"10:00");assert_eq!(t["hotels"]["makkah"],"Hotel");assert!(!t.to_string().contains("private"));}
#[test]fn modern_priority(){let p=json!({"generatorTrace":{"outbound":{"origin":"SKD","airline":"New"}},"selectionDetails":{"flight":{"airline":"Old"}},"hotelNames":{"makkah":"First"},"hotelSelection":{"hotelName":"Second"}});let t=trip(&json!({"status":"completed","updated_at":"time"}),&p);assert_eq!(t["route"]["origin"],"SKD");assert_eq!(t["flight"]["airline"],"New");assert_eq!(t["hotels"]["makkah"],"First");assert_eq!(t["completedAt"],"time");}
#[test]fn absent_data(){let t=trip(&json!({}),&Value::Null);assert_eq!(t["status"],"availability_check");assert!(t["flight"]["airline"].is_null());assert_eq!(identity(&json!({}),123456)["displayName"],"Iumrah Pilgrim");}
}
