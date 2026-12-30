//! Customer fare normalization, ported from ignav-flights.ts and flight-cache.ts.
//! Only verified, temporally consistent provider itineraries are returned.
pub mod curation;
use crate::{flight_expired, valid_airport};
use chrono::{DateTime, NaiveDateTime, SecondsFormat, TimeZone, Utc};
use chrono_tz::Tz;
use serde_json::{json, Value};

fn raw_string(v:&Value)->String {
    match v { Value::Null=>String::new(), Value::String(s)=>s.clone(), _=>v.to_string() }
}
fn trimmed(v:&Value)->Option<String>{v.as_str().map(str::trim).filter(|s|!s.is_empty()).map(str::to_owned)}
fn upper(v:&Value)->String{raw_string(v).trim().to_uppercase()}
fn code(s:&str,n:usize,alpha:bool)->bool{s.len()==n&&s.bytes().all(|b|b.is_ascii_uppercase()||(!alpha&&b.is_ascii_digit()))}
fn number(v:&Value)->f64{v.as_f64().or_else(||v.as_str().and_then(|s|s.trim().parse().ok())).unwrap_or(0.0)}
fn positive(v:&Value)->Option<f64>{let n=number(v);(n.is_finite()&&n>0.0).then_some(n)}
fn numeric(n:f64)->Value{if n.fract()==0.0&&n.abs()<=9_007_199_254_740_991.0{json!(n as i64)}else{json!(n)}}
fn nonnegative_integer(v:&Value)->Value{v.as_f64().filter(|n|n.is_finite()&&*n>=0.0&&n.fract()==0.0).map_or(Value::Null,numeric)}
fn naive(s:&str)->Option<NaiveDateTime>{
    // ISO provider wall clock with minute precision or optional seconds/millis.
    let b=s.as_bytes();
    if !(b.len()==16||b.len()==19||(21..=23).contains(&b.len())){return None;}
    if !s.is_ascii()||b.get(10)!=Some(&b'T') {return None;}
    if b.len()>19&&b.get(19)!=Some(&b'.'){return None;}
    NaiveDateTime::parse_from_str(s,"%Y-%m-%dT%H:%M:%S%.f").or_else(|_|NaiveDateTime::parse_from_str(s,"%Y-%m-%dT%H:%M")).ok()
}
fn instant(s:&str)->Option<i64>{
    if s.len()<16{return None;}
    if let Ok(date)=DateTime::parse_from_rfc3339(s){return Some(date.timestamp_millis());}
    if let Ok(date)=DateTime::parse_from_str(s,"%Y-%m-%dT%H:%M:%S%.f%z"){return Some(date.timestamp_millis());}
    if s.is_ascii()&&s.len()>16&&matches!(s.as_bytes()[16],b'Z'|b'z'|b'+'|b'-'){
        let expanded=format!("{}:00{}",&s[..16],&s[16..]);
        return DateTime::parse_from_rfc3339(&expanded).or_else(|_|DateTime::parse_from_str(&expanded,"%Y-%m-%dT%H:%M:%S%.f%z")).ok().map(|t|t.timestamp_millis());
    }
    // The legacy Worker Date.parse treats timezone-less ISO local timestamps
    // as UTC for safeTimestamp. For fallback conversion use the IANA zone below.
    naive(s).map(|t|t.and_utc().timestamp_millis())
}
fn safe_timestamp(v:&Value)->Option<&str>{let s=v.as_str()?;instant(s).map(|_|s)}
fn zoned_local(value:&Value,timezone:&Value)->Option<String>{
    let target=naive(value.as_str()?.trim())?;
    let tz:Tz=timezone.as_str()?.trim().parse().ok()?;
    let target_ms=target.and_utc().timestamp_millis();
    let wall=|millis:i64|->Option<i64>{let utc=DateTime::<Utc>::from_timestamp_millis(millis)?;Some(tz.from_utc_datetime(&utc.naive_utc()).naive_local().and_utc().timestamp_millis())};
    // Original iterative wall-clock resolution, including the final check
    // rejecting nonexistent DST wall times. Do not guess a timezone.
    let mut t=target_ms;
    for _ in 0..2{t=t.checked_add(target_ms.checked_sub(wall(t)?)?)?;}
    if wall(t)?!=target_ms{return None;}
    Some(DateTime::<Utc>::from_timestamp_millis(t)?.to_rfc3339_opts(SecondsFormat::Millis,true))
}
fn normalized_instant(primary:&Value,fallback:&Value,tz:&Value)->Option<String>{safe_timestamp(primary).map(str::to_owned).or_else(||zoned_local(fallback,tz))}
fn flight_number(v:&Value)->String{
    let s=upper(v);let s=s.trim_start_matches(|c:char|!c.is_ascii_digit());let b=s.as_bytes();
    let digits=if b.last().is_some_and(u8::is_ascii_uppercase){&b[..b.len()-1]}else{b};
    if (1..=4).contains(&digits.len())&&digits.iter().all(u8::is_ascii_digit){s.to_owned()}else{String::new()}
}
fn normalize_segment(v:&Value)->Option<Value>{
    let origin=valid_airport(&raw_string(&v["departure_airport"]))?;
    let destination=valid_airport(&raw_string(&v["arrival_airport"]))?;
    if origin==destination{return None;}
    let departure=normalized_instant(&v["departure_time_utc"],&v["departure_time_local"],&v["departure_timezone"])?;
    let arrival=normalized_instant(&v["arrival_time_utc"],&v["arrival_time_local"],&v["arrival_timezone"])?;
    let dep=instant(&departure)?;let arr=instant(&arrival)?;
    if dep>=arr{return None;}
    let duration=positive(&v["duration_minutes"]).unwrap_or_else(||((arr-dep) as f64/60_000.0).round());
    if duration<=0.0||duration>2880.0{return None;}
    let airline=upper(&v["marketing_carrier_code"]);
    Some(json!({"marketing_carrier_code":if code(&airline,2,false){airline}else{String::new()},"flight_number":flight_number(&v["flight_number"]),
        "operating_carrier_name":trimmed(&v["operating_carrier_name"]),"departure_airport":origin,
        "departure_time_local":safe_timestamp(&v["departure_time_local"]).unwrap_or(&departure),"departure_timezone":v["departure_timezone"].as_str(),"departure_time_utc":departure,
        "arrival_airport":destination,"arrival_time_local":safe_timestamp(&v["arrival_time_local"]).unwrap_or(&arrival),"arrival_timezone":v["arrival_timezone"].as_str(),"arrival_time_utc":arrival,
        "duration_minutes":numeric(duration),"aircraft":trimmed(&v["aircraft"])}))
}
fn normalize_leg(v:&Value,expected:&Value,cabin:&str)->Option<Value>{
    let raw=v["segments"].as_array().filter(|a|(1..=8).contains(&a.len()))?;
    let segments=raw.iter().map(normalize_segment).collect::<Option<Vec<_>>>()?;
    let first=segments.first()?;let last=segments.last()?;
    if first["departure_airport"]!=expected["origin"]||last["arrival_airport"]!=expected["destination"]{return None;}
    let day=expected["departure_date"].as_str()?;
    if !first["departure_time_local"].as_str()?.starts_with(day)&&!first["departure_time_utc"].as_str()?.starts_with(day){return None;}
    for pair in segments.windows(2){
        if pair[0]["arrival_airport"]!=pair[1]["departure_airport"]||instant(pair[1]["departure_time_utc"].as_str()?)? < instant(pair[0]["arrival_time_utc"].as_str()?)?{return None;}
    }
    let dep=first["departure_time_utc"].as_str()?;let arr=last["arrival_time_utc"].as_str()?;
    let duration=positive(&v["duration_minutes"]).unwrap_or(((instant(arr)?-instant(dep)?) as f64/60_000.0).round());
    if !duration.is_finite()||duration<=0.0||duration>5760.0{return None;}
    let airline=trimmed(&v["carrier"]).unwrap_or_else(||first["operating_carrier_name"].as_str().or_else(||first["marketing_carrier_code"].as_str()).unwrap_or("").to_owned());
    let flight=[first["marketing_carrier_code"].as_str()?,first["flight_number"].as_str()?].into_iter().filter(|s|!s.is_empty()).collect::<Vec<_>>().join(" ");
    Some(json!({"airline":airline,"flight_number":flight,"airline_code":first["marketing_carrier_code"],"origin":expected["origin"],"destination":expected["destination"],
        "departure_at":dep,"arrival_at":arr,"duration_minutes":numeric(duration),"stops":segments.len()-1,"cabin_class":cabin,"segments":segments}))
}
#[derive(Clone, Copy, PartialEq)]
enum Audience { Customer, Staff }
fn normalize_itinerary(v:&Value,body:&Value,observed:&str,index:usize,now_ms:i64,audience:Audience)->Option<Value>{
    let amount=v["price"]["amount"].as_f64().filter(|n|n.is_finite()&&*n>0.0)?;
    let status=raw_string(&v["price"]["status"]);
    if audience==Audience::Customer && !status.eq_ignore_ascii_case("verified"){return None;}
    let status=if status.is_empty(){"unverified".to_string()}else{status};
    let currency=raw_string(&v["price"]["currency"]).to_uppercase();if !code(&currency,3,true){return None;}
    let id=v["ignav_id"].as_str().filter(|s|(1..=160).contains(&s.encode_utf16().count())).map(str::to_owned)
        .unwrap_or_else(||format!("fallback-{}-{}",observed.chars().filter(char::is_ascii_digit).collect::<String>(),index+1));
    let expected=body["legs"].as_array()?;let legs=v["legs"].as_array().filter(|a|a.len()==expected.len())?;
    let cabin=v["cabin_class"].as_str().or_else(||body["cabin_class"].as_str())?;
    let legs=legs.iter().zip(expected).map(|(v,expected)|normalize_leg(v,expected,cabin)).collect::<Option<Vec<_>>>()?;
    let bags=if v["bags"].is_object()||v["bags"].is_array(){json!({"carry_on":nonnegative_integer(&v["bags"]["carry_on"]),"checked":nonnegative_integer(&v["bags"]["checked"])})}else{Value::Null};
    let result=json!({"id":id,"source":"ignav","source_name":"Ignav","observed_at":observed,"fare_scope":"total_party","price":{"amount":numeric(amount),"currency":currency,"status":status},"legs":legs,"cabin_class":cabin,"bags":bags,"requires_self_transfer":v["requires_self_transfer"],"ignav_id":id});
    (!flight_expired(&result,now_ms)).then_some(result)
}
pub fn response(body:&Value,upstream:&Value,observed:&str,now_ms:i64)->Option<Value>{
    if !upstream.is_object(){return None;}
    let mut items=Vec::new();
    if !upstream["itineraries"].is_null(){
        let raw=upstream["itineraries"].as_array()?;
        for (i,value) in raw.iter().enumerate(){if let Some(item)=normalize_itinerary(value,body,observed,i,now_ms,Audience::Customer){items.push(item);}}
    }
    Some(json!({"ok":true,"source":"ignav","observed_at":observed,"legs":body["legs"],"itineraries":items,"cache":{"status":"miss","cached_at":observed,"fresh_until":null,"provider_observed_at":observed}}))
}
#[derive(Debug)]
pub struct CalendarFare{pub currency:String,pub total:f64,pub per_traveler:f64}
pub fn traveler_count(body:&Value)->u64{["adults","children","infants_in_seat","infants_on_lap"].iter().map(|key|body[*key].as_u64().unwrap_or(0)).sum()}
pub fn passenger_signature(body:&Value)->String{format!("a{}-c{}-s{}-l{}",body["adults"],body["children"],body["infants_in_seat"],body["infants_on_lap"])}
pub fn calendar_fare(body:&Value,payload:&Value)->Option<CalendarFare>{
    let count=traveler_count(body);if count==0{return None;}
    let mut currency=None::<String>;let mut total=f64::INFINITY;
    for item in payload["itineraries"].as_array()?{
        let Some(amount)=positive(&item["price"]["amount"])else{continue;};
        let c=raw_string(&item["price"]["currency"]).to_uppercase();if !code(&c,3,true){continue;}
        if currency.as_ref().is_some_and(|old|old!=&c){return None;}
        currency=Some(c);total=total.min(amount);
    }
    Some(CalendarFare{currency:currency?,total,per_traveler:total/count as f64})
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn original_search_vectors(){
        let cases:Value=serde_json::from_str(include_str!("../../../tests/fixtures/ignav-parity.json")).unwrap();
        for case in cases.as_array().unwrap(){
            let now=instant(case["observed"].as_str().unwrap()).unwrap();
            let body:Value=serde_json::from_str(&crate::search_cache::search_identity(&case["query"],now).unwrap()).unwrap();
            assert_eq!(body,case["normalized"],"{}",case["name"]);
            let result=response(&body,&case["upstream"],case["observed"].as_str().unwrap(),now).unwrap();
            assert_eq!(result,case["expected"],"{}",case["name"]);
            let fare=calendar_fare(&body,&result);
            match (fare,case["fare"].is_null()){
                (None,true)=>{},(Some(f),false)=>{assert_eq!(f.currency,case["fare"]["currency"].as_str().unwrap());assert_eq!(f.total,case["fare"]["total"].as_f64().unwrap());assert!((f.per_traveler-case["fare"]["perTraveler"].as_f64().unwrap()).abs()<1e-10);},_=>panic!("calendar parity: {}",case["name"]),
            }
        }
    }
    #[test]fn timezone_and_dst(){assert_eq!(zoned_local(&json!("2099-01-02T12:00:00"),&json!("Asia/Tashkent")).as_deref(),Some("2099-01-02T07:00:00.000Z"));assert!(zoned_local(&json!("2026-03-08T02:30:00"),&json!("America/New_York")).is_none());assert!(zoned_local(&json!("2026-01-02T12:00:00"),&json!("not-a-zone")).is_none());}
}
