//! Pure contract helpers from HotelsWorker handleClientAccount and Web Dashboard.
use serde_json::{json,Value};

fn truthy(v:&Value)->bool {match v {Value::Null=>false,Value::Bool(v)=>*v,Value::Number(v)=>v.as_f64().is_some_and(|n|n!=0.0),Value::String(v)=>!v.is_empty(),_=>true}}
pub fn js_string(v:&Value)->String {match v {Value::Null=>"null".into(),Value::Bool(v)=>v.to_string(),Value::Number(v)=>v.to_string(),Value::String(v)=>v.clone(),Value::Array(v)=>v.iter().map(|x|if x.is_null(){String::new()}else{js_string(x)}).collect::<Vec<_>>().join(","),Value::Object(_)=>"[object Object]".into()}}
pub fn decode_id(body:&Value)->u64 {
    let v=if truthy(&body["iumrahID"]){&body["iumrahID"]}else{&body["id"]};
    let v=js_string(v);let v=v.trim();
    if (6..=8).contains(&v.len())&&v.bytes().all(|b|b.is_ascii_digit()){v.parse().unwrap_or(0)}else{0}
}
fn clean(v:&Value,max:usize)->String {
    if v.is_null(){return String::new();}
    let v=js_string(v).replace('\0',"");let mut len=0;
    v.trim().chars().take_while(|c|{len+=c.len_utf16();len<=max}).collect()
}
fn name(v:&Value)->String {super::hotel_name(Some(&clean(v,120)),120)}
#[derive(Debug)]
pub struct ProfileInput {pub first_name:String,pub last_name:String,pub display_name:String,pub phone:String,pub email:String,pub telegram:String,pub whatsapp:String}
pub fn profile_input(body:&Value)->Result<ProfileInput,&'static str>{
    if !truthy(body){return Err("INVALID_JSON");}
    let first_name=name(&body["firstName"]);let last_name=name(&body["lastName"]);
    if first_name.is_empty()||last_name.is_empty(){return Err("PROFILE_NAME_REQUIRED");}
    Ok(ProfileInput{display_name:format!("{first_name} {last_name}"),first_name,last_name,phone:clean(&body["phone"],100),email:clean(&body["email"],220),telegram:clean(&body["telegram"],120),whatsapp:clean(&body["whatsapp"],120)})
}
fn str_value(v:&Value)->&str{v.as_str().unwrap_or("")}
fn first_text<'a>(values:&[&'a Value])->&'a str{values.iter().map(|v|str_value(v)).find(|v|!v.is_empty()).unwrap_or("")}
fn format_id(v:&Value)->String{if v.is_null(){return String::new();}let digits:String=js_string(v).chars().filter(char::is_ascii_digit).collect();if digits.is_empty(){digits}else{format!("{digits:0>8}")}}
/// Projection only. The HTTP dashboard must wait for the canonical trip detail
/// lifecycle, assignment and eSIM operations; this helper does not replace them.
pub fn dashboard_trip(value:&Value)->Value{
    let trip=&value["trip"];let booking=&value["booking"];let input=&booking["input"];let route=&booking["route"];let hotels=&booking["hotelNames"];let selection=&booking["selectionDetails"];let flight=&selection["flight"];
    json!({"bookingID":first_text(&[&trip["bookingID"],&booking["id"]]),"bookingDisplayNumber":str_value(&trip["bookingDisplayNumber"]),"status":first_text(&[&trip["status"],&booking["status"]]),"pilgrimID":format_id(&trip["pilgrimID"]),"startDate":first_text(&[&trip["startDate"],&input["startDate"]]),"endDate":first_text(&[&trip["endDate"],&input["endDate"]]),"route":{"origin":first_text(&[&flight["outboundOrigin"],&route["originCode"],&input["originCode"]]),"destination":first_text(&[&flight["outboundDestination"],&route["outboundDestination"]]),"returnOrigin":first_text(&[&flight["returnOrigin"],&route["returnOrigin"]]),"returnDestination":str_value(&flight["returnDestination"])},"flight":{"airline":str_value(&flight["airline"]),"outboundAt":first_text(&[&flight["outboundDepartureAt"],&flight["outboundAt"]]),"inboundAt":first_text(&[&flight["returnDepartureAt"],&flight["inboundAt"]]),"summary":str_value(&booking["flight"])},"hotels":{"makkah":first_text(&[&hotels["makkah"],&selection["makkahHotel"]["name"]]),"madinah":first_text(&[&hotels["madinah"],&selection["madinahHotel"]["name"]])}})
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn canonical_vectors(){
        let vectors:Value=serde_json::from_str(include_str!("../../../tests/fixtures/legacy-hotel-oracle.json")).unwrap();
        for v in vectors["ids"].as_array().unwrap(){assert_eq!(decode_id(&v["input"]),v["expected"].as_u64().unwrap());}
        for v in vectors["profiles"].as_array().unwrap(){let actual=match profile_input(&v["input"]){Ok(p)=>json!({"firstName":p.first_name,"lastName":p.last_name,"displayName":p.display_name,"phone":p.phone,"email":p.email,"telegram":p.telegram,"whatsapp":p.whatsapp}),Err("INVALID_JSON")=>json!({"error":"INVALID_JSON"}),Err(e)=>json!({"ok":false,"error":e})};assert_eq!(actual,v["expected"],"{}",v["input"]);}
        for v in vectors["dashboard"].as_array().unwrap(){assert_eq!(dashboard_trip(&v["input"]),v["expected"],"{}",v["input"]);}
    }
}
