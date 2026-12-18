//! Canonical Care request normalization. Client prices remain untrusted attachments.
use serde_json::{json, Value};
fn clean(v: &Value, max: usize) -> String {
    let mut n = 0;
    v.as_str()
        .unwrap_or("")
        .trim()
        .chars()
        .take_while(|c| {
            n += c.len_utf16();
            n <= max
        })
        .collect()
}
fn fallback(v: String, d: &str) -> String {
    if v.is_empty() {
        d.into()
    } else {
        v
    }
}
fn nullable(v: String) -> Value {
    if v.is_empty() {
        Value::Null
    } else {
        json!(v)
    }
}
fn number(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Null => Some(0.),
        Value::Bool(b) => Some(if *b { 1. } else { 0. }),
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let s = s.trim();
            if s.is_empty() {
                Some(0.)
            } else if let Some(s) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                u64::from_str_radix(s, 16).ok().map(|n| n as f64)
            } else if let Some(s) = s.strip_prefix("0b").or_else(|| s.strip_prefix("0B")) {
                u64::from_str_radix(s, 2).ok().map(|n| n as f64)
            } else if let Some(s) = s.strip_prefix("0o").or_else(|| s.strip_prefix("0O")) {
                u64::from_str_radix(s, 8).ok().map(|n| n as f64)
            } else {
                s.parse().ok()
            }
        }
        Value::Array(a) => {
            if a.is_empty() {
                Some(0.)
            } else if a.len() == 1 {
                match &a[0] {
                    Value::Null => Some(0.),
                    Value::Bool(_) | Value::Object(_) => None,
                    x => number(Some(x)),
                }
            } else {
                None
            }
        }
        _ => None,
    }
}
fn integer(v: Option<&Value>, d: i64, min: i64, max: i64) -> i64 {
    number(v)
        .filter(|n| n.is_finite())
        .map(|n| (n + 0.5).floor().clamp(min as f64, max as f64) as i64)
        .unwrap_or(d)
}
pub fn limit(v: Option<&str>) -> i64 {
    let v = v.map(|s| json!(s));
    integer(v.as_ref(), 100, 1, 250)
}
fn date(v: &Value, day: bool) -> bool {
    let b = v.as_str().unwrap_or("").as_bytes();
    b.len() == if day { 10 } else { 7 }
        && b.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
}
fn uuid(v: &Value) -> bool {
    let b = v.as_str().unwrap_or("").as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                *c == b'-'
            } else {
                c.is_ascii_digit() || matches!(*c, b'a'..=b'f')
            }
        })
}
pub fn valid_id(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 17
        && b.starts_with(b"CARE-")
        && b[5..9].iter().all(u8::is_ascii_digit)
        && b[9] == b'-'
        && b[10..]
            .iter()
            .all(|c| c.is_ascii_uppercase() || matches!(*c, b'2'..=b'9'))
}
pub fn status(v: &Value) -> Option<String> {
    let s = clean(v, 60).replace('-', "_").to_uppercase();
    [
        "CARE_REQUEST",
        "IN_REVIEW",
        "QUOTING",
        "READY",
        "CONTACTED",
        "CANCELLED",
        "COMPLETED",
    ]
    .contains(&s.as_str())
    .then_some(s)
}
pub fn status_filter(v: &str) -> String {
    clean(&json!(v), 60).to_uppercase()
}
pub fn normalize(body: &Value) -> Result<Value, &'static str> {
    let c = |k: &str, m: usize| clean(&body[k], m);
    let i = |k: &str, d, min, max| integer(body.get(k), d, min, max);
    let b = |k: &str, d| body[k].as_bool().unwrap_or(d);
    let first = c("firstName", 80);
    let phone = c("phone", 80);
    let origin = c("originCode", 8).to_uppercase();
    let timing = c("timingMode", 40);
    let start = nullable(c("exactStartDate", 20));
    let end = nullable(c("exactEndDate", 20));
    let month = nullable(c("preferredMonth", 20));
    if first.is_empty()
        || phone.is_empty()
        || origin.len() != 3
        || !origin.bytes().all(|b| b.is_ascii_uppercase())
    {
        return Err("CARE_REQUEST_CONTACT_OR_ORIGIN_REQUIRED");
    }
    if !["flexible_month", "exact_dates"].contains(&timing.as_str()) {
        return Err("CARE_REQUEST_TIMING_INVALID");
    }
    if timing == "exact_dates" {
        if !date(&start, true) || !date(&end, true) {
            return Err("CARE_REQUEST_DATES_REQUIRED");
        }
        if end.as_str() <= start.as_str() {
            return Err("CARE_REQUEST_DATE_RANGE_INVALID");
        }
    }
    if timing == "flexible_month" && !date(&month, false) {
        return Err("CARE_REQUEST_MONTH_REQUIRED");
    }
    let cfg = &body["configuration"];
    let n = json!({
    "clientRequestID":if uuid(&body["clientRequestID"]){body["clientRequestID"].clone()}else{Value::Null},
    "locale":fallback(c("locale",16),"ru"),"firstName":first,"lastName":c("lastName",80),"phone":phone,"telegram":c("telegram",120),"accountID":null,
    "originCode":origin,"timingMode":timing,"preferredMonth":month,"flexibleWindowDays":if timing=="flexible_month"{json!(i("flexibleWindowDays",7,0,31))}else{Value::Null},
    "exactStartDate":start,"exactEndDate":end,"adults":i("adults",1,1,20),"children":i("children",0,0,20),"infants":i("infants",0,0,10),"rooms":i("rooms",1,1,10),
    "scope":fallback(c("scope",40),"makkahAndMadinah"),"firstSaudiCity":nullable(c("firstSaudiCity",20)),"priority":fallback(c("priority",40),"balanced"),"hotelClass":i("hotelClass",4,3,5),
    "transferPreference":fallback(c("transferPreference",40),"comfortable"),"directFlightsPreferred":b("directFlightsPreferred",false),"checkedBaggagePreferred":b("checkedBaggagePreferred",true),"includeZiyarat":b("includeZiyarat",true),"includeESIM":b("includeESIM",true),
    "guidePreference":fallback(c("guidePreference",24),"voice"),"budgetUSD":if body["budgetUSD"].is_null(){Value::Null}else{json!(i("budgetUSD",0,0,100000))},"notes":c("notes",2000),
    "configuration":if (cfg.is_object()||cfg.is_array())&&cfg.to_string().encode_utf16().count()<=64000{cfg.clone()}else{Value::Null}
    });
    for (k, allowed, error) in [
        (
            "scope",
            &["makkahOnly", "makkahAndMadinah"][..],
            "CARE_REQUEST_SCOPE_INVALID",
        ),
        (
            "firstSaudiCity",
            &["JED", "MED"],
            "CARE_REQUEST_FIRST_CITY_INVALID",
        ),
        (
            "priority",
            &["lowest_price", "near_haram", "balanced", "premium"],
            "CARE_REQUEST_PRIORITY_INVALID",
        ),
        (
            "transferPreference",
            &["comfortable", "private_suv", "vip"],
            "CARE_REQUEST_TRANSFER_INVALID",
        ),
        (
            "guidePreference",
            &["none", "voice", "live"],
            "CARE_REQUEST_GUIDE_INVALID",
        ),
    ] {
        if !(k == "firstSaudiCity" && n[k].is_null())
            && !allowed.contains(&n[k].as_str().unwrap_or(""))
        {
            return Err(error);
        }
    }
    Ok(n)
}
