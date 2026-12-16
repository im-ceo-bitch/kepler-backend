//! Travelpayouts Data API contract from package-engine/src/aviasales-data.ts.
//! Observations are cached fares, never synthesized bookable itineraries.
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use url::Url;

const API_ORIGIN: &str = "https://api.travelpayouts.com";
const BOOKING_ORIGIN: &str = "https://www.aviasales.com";

fn field<'a>(params: &'a [(String, String)], key: &str) -> Option<&'a str> {
    params.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}
fn normalized_iata(raw: Option<&str>) -> Option<String> {
    super::valid_airport(raw.unwrap_or_default())
}
// Deliberately preserve the legacy YYYY-MM[/DD] shape check, not a new
// calendar-validity constraint (the provider decides whether the date exists).
fn date_shape(value: &str) -> bool {
    let b = value.as_bytes();
    matches!(b.len(), 7 | 10) && b.iter().enumerate().all(|(i, c)| {
        if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() }
    })
}
fn normalized_date(raw: Option<&str>) -> Option<String> {
    let v = raw.unwrap_or_default().trim();
    date_shape(v).then(|| v.to_owned())
}
fn bool_param(value: Option<&str>) -> bool { matches!(value, Some("true" | "1")) }
fn int_param(value: Option<&str>, fallback: u32, min: u32, max: u32) -> u32 {
    // JavaScript Number(null) and Number("") are 0, so omitted values clamp
    // to the minimum in the original endpoint (even when fallback is 30).
    let raw = value.unwrap_or_default().trim();
    let parsed = if raw.is_empty() { Some(0.0) } else { raw.parse::<f64>().ok() };
    parsed.filter(|n| n.is_finite()).map_or(fallback, |n| n.trunc().clamp(f64::from(min), f64::from(max)) as u32)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View { Calendar, Offers, Direct }
#[derive(Debug)]
pub struct Query {
    pub view: View,
    pub origin: String,
    pub destination: String,
    pub departure: String,
    pub return_at: Option<String>,
    pub currency: String,
    pub direct: bool,
    pub fresh: bool,
    limit: u32,
    page: u32,
}
impl Query {
    pub fn parse(params: &[(String, String)]) -> Result<Self, &'static str> {
        let get = |key| field(params, key);
        let required = "origin, destination and departure are required";
        let origin = normalized_iata(get("origin")).ok_or(required)?;
        let destination = normalized_iata(get("destination")).ok_or(required)?;
        let departure = normalized_date(get("departure")).ok_or(required)?;
        if origin == destination { return Err("origin and destination must differ"); }
        let view = match get("view").unwrap_or("offers").trim().to_ascii_lowercase().as_str() {
            "calendar" => View::Calendar, "offers" => View::Offers, "direct" => View::Direct,
            _ => return Err("Unsupported view"),
        };
        let raw_currency = get("currency").unwrap_or("usd").trim().to_ascii_lowercase();
        let currency = if raw_currency.len() == 3 && raw_currency.bytes().all(|b| b.is_ascii_lowercase()) { raw_currency } else { "usd".into() };
        Ok(Self { view, origin, destination, departure, return_at: normalized_date(get("return")), currency,
            direct: view == View::Direct || bool_param(get("direct")), fresh: bool_param(get("fresh")),
            limit: int_param(get("limit"),30,1,100), page: int_param(get("page"),1,1,1000) })
    }
    pub fn cache_control(&self) -> &'static str {
        if self.fresh { "no-store" } else { "public, max-age=300, s-maxage=900" }
    }
    pub fn upstream(&self, monthly_fallback: bool) -> String {
        let grouped = self.view == View::Calendar && !monthly_fallback;
        let path = if grouped { "/aviasales/v3/grouped_prices" } else { "/aviasales/v3/prices_for_dates" };
        // All user parameters are validated ASCII date/currency/IATA/integers.
        let mut url = Url::parse(&format!("{API_ORIGIN}{path}")).expect("constant provider URL");
        {
            let mut p = url.query_pairs_mut();
            p.append_pair("origin", &self.origin).append_pair("destination", &self.destination);
            if grouped {
                p.append_pair("currency", &self.currency).append_pair("departure_at", &self.departure)
                    .append_pair("group_by", "departure_at").append_pair("direct", if self.direct { "true" } else { "false" });
            } else {
                p.append_pair("departure_at", &self.departure).append_pair("currency", &self.currency)
                    .append_pair("sorting", "price").append_pair("unique", "false");
                if monthly_fallback {
                    p.append_pair("one_way", "true").append_pair("direct", if self.direct { "true" } else { "false" }).append_pair("limit", "100");
                } else {
                    p.append_pair("direct", if self.direct { "true" } else { "false" })
                        .append_pair("one_way", if self.return_at.is_some() { "false" } else { "true" })
                        .append_pair("limit", &self.limit.to_string()).append_pair("page", &self.page.to_string());
                }
            }
            if !monthly_fallback { if let Some(date) = &self.return_at { p.append_pair("return_at",date); } }
        }
        url.to_string()
    }
    pub fn response(&self, currency: &Value, rows: Vec<Value>, now: &str) -> Value {
        let mut response = json!({"ok":true,"source":"aviasales-data","sourceFreshness":"recent-search-cache","generatedAt":now,
            "currency": if currency.is_null() { json!(self.currency) } else { currency.clone() },
            "query":{"origin":self.origin,"destination":self.destination,"departure":self.departure,"return":self.return_at,"direct":self.direct}});
        response[if self.view == View::Calendar { "days" } else { "offers" }] = json!(rows);
        response
    }
}

fn js_string(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() { i.to_string() }
            else if let Some(i) = n.as_u64() { i.to_string() }
            else { n.as_f64().map_or_else(||n.to_string(), |f|f.to_string()) }
        },
        Value::Bool(b) => b.to_string(),
        Value::Array(a) => a.iter().map(js_string).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}
fn coalesce<'a>(value: &'a Value, keys: &[&str]) -> &'a Value {
    keys.iter().find_map(|k| value.get(*k).filter(|v|!v.is_null())).unwrap_or(&Value::Null)
}
fn number(value: &Value) -> f64 {
    match value {
        Value::Null => 0.0,
        Value::Bool(b) => if *b {1.0} else {0.0},
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        _ => {let raw=js_string(value);let raw=raw.trim();if raw.is_empty(){0.0}else{raw.parse().unwrap_or(f64::NAN)}}
    }
}
fn numeric(value: f64) -> Value {
    if !value.is_finite() { Value::Null }
    else if value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_991.0 { json!(value as i64) }
    else { json!(value) }
}
fn nonnegative(value: &Value) -> Value {
    let n = number(value);
    numeric(if n.is_nan() {n} else {n.max(0.0)})
}
fn optional_number(value: &Value) -> Value {
    if value.is_null() {Value::Null} else {nonnegative(value)}
}
fn upper(value: &Value) -> String { js_string(value).to_uppercase() }
fn nullable_text(value: &Value, trim: bool) -> Value {
    value.as_str().filter(|s|if trim {!s.trim().is_empty()} else {!s.is_empty()}).map_or(Value::Null, |s|json!(s))
}
fn booking_url(value: &Value) -> Option<String> {
    let path = value.as_str()?.strip_prefix('/')?;
    let relative = if path.starts_with("search/") {format!("/{path}")} else {format!("/search/{}",path.trim_start_matches('/'))};
    let result = Url::parse(BOOKING_ORIGIN).ok()?.join(&relative).ok()?;
    (result.scheme()=="https" && result.host_str()==Some("www.aviasales.com")).then(||result.to_string())
}
pub fn normalize_offer(item: &Value, index: usize) -> Value {
    let mut id = ["origin","destination","departure_at","return_at","airline","flight_number","price"].iter()
        .map(|key|js_string(&item[*key])).collect::<Vec<_>>();
    id.push(index.to_string());
    let return_airline = upper(coalesce(item,&["return_airline_code","return_airline","airline_back"]));
    let return_number = coalesce(item,&["return_flight_number","flight_number_back"]);
    json!({"id":id.join("|"),"origin":upper(&item["origin"]),"destination":upper(&item["destination"]),
        "originAirport":upper(coalesce(item,&["origin_airport","origin"])),"destinationAirport":upper(coalesce(item,&["destination_airport","destination"])),
        "price":numeric(number(&item["price"])),"airlineCode":upper(&item["airline"]),"flightNumber":js_string(&item["flight_number"]),
        "departureAt":js_string(&item["departure_at"]),"arrivalAt":nullable_text(&item["arrival_at"],true),"returnAt":nullable_text(&item["return_at"],false),
        "returnAirlineCode":if return_airline.is_empty(){Value::Null}else{json!(return_airline)},
        "returnFlightNumber":if return_number.is_null(){Value::Null}else{json!(js_string(return_number))},
        "transfers":nonnegative(&item["transfers"]),"returnTransfers":optional_number(&item["return_transfers"]),
        "durationMinutes":nonnegative(coalesce(item,&["duration_to","duration"])),"returnDurationMinutes":optional_number(&item["duration_back"]),
        "bookingUrl":booking_url(&item["link"])})
}

pub fn offers(payload: &Value) -> Vec<Value> {
    let mut rows = payload["data"].as_array().into_iter().flatten().enumerate().map(|(i,v)|normalize_offer(v,i))
        .filter(|v|v["price"].as_f64().is_some_and(|n|n>0.0) && v["departureAt"].as_str().is_some_and(|s|!s.is_empty())).collect::<Vec<_>>();
    rows.sort_by(|a,b|number(&a["price"]).total_cmp(&number(&b["price"])));
    rows
}

// serde_json's ordinary object map is sorted by key; the legacy offer ID
// includes the insertion index of Object.entries. Preserve provider order here
// without changing serde_json's global feature set or other engine cache keys.
#[derive(Default)]
struct OrderedRows(Vec<(String,Value)>);
impl<'de> Deserialize<'de> for OrderedRows {
    fn deserialize<D:Deserializer<'de>>(d:D)->Result<Self,D::Error>{
        struct RowsVisitor;
        impl<'de> Visitor<'de> for RowsVisitor {
            type Value=OrderedRows;
            fn expecting(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{f.write_str("date-keyed fare object")}
            fn visit_map<M:MapAccess<'de>>(self,mut map:M)->Result<Self::Value,M::Error>{
                let mut rows=Vec::<(String,Value)>::new();
                let mut indexes=HashMap::<String,usize>::new();
                while let Some((key,value))=map.next_entry::<String,Value>()?{
                    if let Some(&index)=indexes.get(&key){rows[index].1=value;}else{indexes.insert(key.clone(),rows.len());rows.push((key,value));}
                }
                Ok(OrderedRows(rows))
            }
        }
        d.deserialize_map(RowsVisitor)
    }
}
#[derive(Deserialize)]
pub struct GroupedEnvelope {
    #[serde(default)] pub success: Option<bool>,
    #[serde(default)] pub currency: Value,
    #[serde(default)] pub error: Value,
    #[serde(default)] data: Option<OrderedRows>,
}
impl GroupedEnvelope {
    pub fn parse(bytes:&[u8])->Result<Self,serde_json::Error>{serde_json::from_slice(bytes)}
    pub fn calendar(&self,q:&Query)->Calendar {
        let mut result=Calendar::default();
        if let Some(data)=&self.data {for (date,item) in &data.0 {result.add(q,date,item);}}
        result
    }
}
#[derive(Default)]
pub struct Calendar(BTreeMap<String,Value>);
impl Calendar {
    fn add(&mut self,q:&Query,date:&str,item:&Value){
        if date.len()!=10 || !date_shape(date) || !date.starts_with(&q.departure) {return;}
        let mut row=normalize_offer(item,self.0.len());
        let Some(price)=row["price"].as_f64().filter(|n|*n>0.0) else{return;};
        if row["origin"]=="" {row["origin"]=json!(q.origin);}
        if row["destination"]=="" {row["destination"]=json!(q.destination);}
        row["date"]=json!(date);
        if self.0.get(date).is_none_or(|old|number(&old["price"])>price) {self.0.insert(date.to_owned(),row);}
    }
    pub fn sparse(&self)->bool{self.0.len()<15}
    pub fn merge_month(&mut self,q:&Query,payload:&Value){
        if let Some(items)=payload["data"].as_array(){for item in items{
            let departure=js_string(&item["departure_at"]);
            if let Some(day)=departure.get(..10){self.add(q,day,item);}
        }}
    }
    pub fn rows(self)->Vec<Value>{self.0.into_values().collect()}
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_differential_vectors(){
        let vectors:Value=serde_json::from_str(include_str!("../../../tests/fixtures/aviasales-parity.json")).unwrap();
        for case in vectors.as_array().unwrap(){
            let params:Vec<(String,String)>=serde_json::from_value(case["params"].clone()).unwrap();
            let q=Query::parse(&params);
            let expected=&case["expected"];
            if expected["status"]==400 {assert_eq!(q.unwrap_err(),expected["body"]["error"].as_str().unwrap(),"{}",case["name"]);continue;}
            let q=q.unwrap();
            let payloads=case["payloads"].as_array().unwrap();
            assert_eq!(q.upstream(false),expected["urls"][0].as_str().unwrap(),"{}",case["name"]);
            assert_eq!(q.cache_control(),expected["cacheControl"].as_str().unwrap());
            let now=expected["body"]["generatedAt"].as_str().unwrap();
            let actual=if q.view==View::Calendar{
                let envelope=GroupedEnvelope::parse(payloads[0].as_str().unwrap().as_bytes()).unwrap();
                let mut calendar=envelope.calendar(&q);
                if calendar.sparse(){assert_eq!(q.upstream(true),expected["urls"][1].as_str().unwrap());
                    if let Some(raw)=payloads.get(1).and_then(Value::as_str){calendar.merge_month(&q,&serde_json::from_str(raw).unwrap());}
                }
                q.response(&envelope.currency,calendar.rows(),now)
            }else{
                let payload:Value=serde_json::from_str(payloads[0].as_str().unwrap()).unwrap();
                q.response(&payload["currency"],offers(&payload),now)
            };
            assert_eq!(&actual,&expected["body"],"{}",case["name"]);
        }
    }
    #[test]fn invalid_and_external_links(){assert_eq!(booking_url(&json!("https://evil.invalid")),None);assert_eq!(booking_url(&json!("//evil.invalid/x")).as_deref(),Some("https://www.aviasales.com/search/evil.invalid/x"));}
}
