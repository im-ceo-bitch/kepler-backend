//! Normalization and legacy cache identity for the broad IGNAV customer search.
use super::{day, flight_expired, origin_offset, valid_airport};
use chrono::{DateTime, TimeDelta};
use serde_json::{json, Value};

fn integer(v:&Value,min:u64,max:u64)->Option<u64>{v.as_f64().filter(|n| n.is_finite()&&n.fract()==0.0&&*n>=min as f64&&*n<=max as f64).map(|n|n as u64)}
fn optional(v:&Value,min:u64,max:u64)->bool{v.is_null()||integer(v,min,max).is_some()}
fn count(v:&Value,default:u64,min:u64,max:u64)->Option<u64>{if v.is_null(){Some(default)}else{integer(v,min,max)}}
fn airlines(v:&Value)->Option<Vec<String>>{
    if v.is_null(){return Some(Vec::new());}
    let a=v.as_array()?;
    if a.is_empty()||a.len()>40{return None;}
    a.iter().map(|v|{let s=v.as_str()?.trim().to_ascii_uppercase();(s.len()==2&&s.bytes().all(|b|b.is_ascii_alphanumeric())).then_some(s)}).collect()
}
fn time_range(v:&Value)->bool{
    if v.is_null(){return true;}
    if !v.is_object(){return false;}
    let keys=["earliest_hour","latest_hour","arrival_earliest_hour","arrival_latest_hour"];
    if !keys.iter().any(|k|!v[*k].is_null())||!keys.iter().all(|k|optional(&v[*k],0,23)){return false;}
    for pair in keys.chunks_exact(2){if let (Some(a),Some(b))=(integer(&v[pair[0]],0,23),integer(&v[pair[1]],0,23)){if a>b{return false;}}}
    true
}
/// JSON property order is part of the historical SHA-256 cache identity. The
/// interpolated strings are validated ASCII codes/dates, never arbitrary JSON.
pub fn search_identity(raw:&Value,now_ms:i64)->Result<String,&'static str>{
    let legs=raw["legs"].as_array().filter(|a|(1..=2).contains(&a.len())).ok_or("INVALID_LEGS")?;
    let mut normalized=Vec::new();let mut previous=String::new();
    for leg in legs{
        let o=leg["origin"].as_str().and_then(valid_airport).ok_or("INVALID_ROUTE")?;
        let d=leg["destination"].as_str().and_then(valid_airport).filter(|d|d!=&o).ok_or("INVALID_ROUTE")?;
        let date=leg["departure_date"].as_str().unwrap_or("").trim();
        let parsed=day(date).ok_or("INVALID_DATE")?;
        let today=DateTime::from_timestamp_millis(now_ms).and_then(|t|t.checked_add_signed(TimeDelta::hours(origin_offset(&o).unwrap_or(0)))).ok_or("INVALID_DATE")?.date_naive();
        if parsed<today{return Err("FLIGHT_DATE_EXPIRED");}
        if date<previous.as_str(){return Err("INVALID_DATE_ORDER");}previous=date.to_owned();
        if !optional(&leg["max_stops"],0,2){return Err("INVALID_MAX_STOPS");}
        if !time_range(&leg["departure_time_range"]){return Err("INVALID_TIME_RANGE");}
        normalized.push(format!(r#"{{"origin":"{o}","destination":"{d}","departure_date":"{date}"}}"#));
    }
    let a=count(&raw["adults"],1,1,9).ok_or("INVALID_PASSENGERS")?;
    let c=count(&raw["children"],0,0,8).ok_or("INVALID_PASSENGERS")?;
    let s=count(&raw["infants_in_seat"],0,0,8).ok_or("INVALID_PASSENGERS")?;
    let l=count(&raw["infants_on_lap"],0,0,8).ok_or("INVALID_PASSENGERS")?;
    if a+c+s+l>9||l>a{return Err("INVALID_PASSENGERS");}
    let cabin=if raw["cabin_class"].is_null(){"economy"}else{raw["cabin_class"].as_str().ok_or("INVALID_CABIN")?};
    if !matches!(cabin,"economy"|"premium_economy"|"business"|"first"){return Err("INVALID_CABIN");}
    if !optional(&raw["min_carry_on_bags"],0,9)||!optional(&raw["min_checked_bags"],0,9){return Err("INVALID_BAGS");}
    if !optional(&raw["max_price"],1,1_000_000){return Err("INVALID_MAX_PRICE");}
    let inc=airlines(&raw["airlines_include"]).ok_or("INVALID_AIRLINES_INCLUDE")?;
    let exc=airlines(&raw["airlines_exclude"]).ok_or("INVALID_AIRLINES_EXCLUDE")?;
    if inc.iter().any(|v|exc.contains(v)){return Err("CONFLICTING_AIRLINE_FILTERS");}
    if raw.get("allow_self_transfer").is_some_and(|v|!v.is_boolean()){return Err("INVALID_SELF_TRANSFER");}
    Ok(format!(r#"{{"legs":[{}],"adults":{a},"children":{c},"infants_in_seat":{s},"infants_on_lap":{l},"cabin_class":"{cabin}","allow_self_transfer":true,"market":"US"}}"#,normalized.join(",")))
}
/// Never return corrupt/non-object or failed provider results as cache hits.
pub fn cached_response(row:&Value,now_ms:i64)->Option<Value>{
    let mut payload:Value=serde_json::from_str(row["response_json"].as_str()?).ok()?;
    if payload["ok"]!=true||payload["source"]!="ignav"{return None;}
    let items=payload.get_mut("itineraries")?.as_array_mut()?;
    items.retain(|item|item.is_object()&&!flight_expired(item,now_ms));
    payload["cache"]=json!({"status":"hit","cached_at":row["cached_at"].as_str()?,"fresh_until":row["fresh_until"].as_str()?,"provider_observed_at":row["provider_observed_at"].as_str()?});
    Some(payload)
}

#[cfg(test)]
mod tests{
    use super::*;
    fn body()->Value{json!({"legs":[{"origin":" tas ","destination":"jed","departure_date":"2099-01-02"}],"adults":2})}
    #[test]fn stable_order(){assert_eq!(search_identity(&body(),0).unwrap(),r#"{"legs":[{"origin":"TAS","destination":"JED","departure_date":"2099-01-02"}],"adults":2,"children":0,"infants_in_seat":0,"infants_on_lap":0,"cabin_class":"economy","allow_self_transfer":true,"market":"US"}"#);}
    #[test]fn filters_do_not_fragment_cache(){let a=body();let mut b=a.clone();b["max_price"]=json!(500);b["allow_self_transfer"]=json!(false);b["legs"][0]["max_stops"]=json!(0);assert_eq!(search_identity(&a,0),search_identity(&b,0));}
    #[test]fn invalid_passengers(){let mut b=body();b["infants_on_lap"]=json!(3);assert_eq!(search_identity(&b,0),Err("INVALID_PASSENGERS"));}
    #[test]fn invalid_dates(){let mut b=body();b["legs"][0]["departure_date"]=json!("2099-02-30");assert_eq!(search_identity(&b,0),Err("INVALID_DATE"));}
    #[test]fn cache_expired_departures(){let row=json!({"response_json":json!({"ok":true,"source":"ignav","itineraries":[{"legs":[{"origin":"TAS","departure_at":"1970-01-01T00:00:00Z"}]},{"legs":[{"origin":"TAS","departure_at":"2099-01-01T00:00:00Z"}]}]}).to_string(),"cached_at":"a","fresh_until":"b","provider_observed_at":"c"});let result=cached_response(&row,1).unwrap();assert_eq!(result["itineraries"].as_array().unwrap().len(),1);assert_eq!(result["cache"]["status"],"hit");}
    #[test]fn corrupt_cache(){assert!(cached_response(&json!({"response_json":"[]"}),0).is_none());}
}
