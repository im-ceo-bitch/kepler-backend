//! Pick least-recently monitored routes, favouring scheduled flights without a current quote.
use crate::{normalize_identity, normalize_offer};
use chrono::{DateTime, Duration, NaiveDate};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Debug)]
pub struct Search {
    pub key: String,
    pub origin: String,
    pub destination: String,
    pub date: String,
}
pub fn plan(
    day: NaiveDate,
    cap: usize,
    history: &BTreeMap<String, String>,
    missing: &BTreeSet<String>,
) -> Vec<Search> {
    let mut all = vec![];
    for d in 0..=30 {
        let date = (day + Duration::days(d)).to_string();
        for u in [
            "TAS", "FEG", "NMA", "AZN", "SKD", "BHK", "KSQ", "TMJ", "UGC",
        ] {
            for sa in ["JED", "MED", "TIF"] {
                for (origin, destination) in [(u, sa), (sa, u)] {
                    let key = format!("{origin}|{destination}|{date}");
                    let last = history.get(&key).cloned().unwrap_or_default();
                    all.push((last, d, key, origin, destination, date.clone()));
                }
            }
        }
    }
    all.sort();
    let mut taken = BTreeSet::new();
    let mut batch = Vec::new();
    for pass in 0..4 {
        let mut count = 0;
        for (_, offset, key, origin, destination, date) in &all {
            if batch.len() >= cap.min(60) || (pass <= 1 && count == 20) {
                break;
            }
            if match pass {
                0 => !missing.contains(key),
                1 => *offset > 7,
                2 => *offset <= 7,
                _ => false,
            } {
                continue;
            }
            if taken.insert(key) {
                batch.push(Search {
                    key: key.clone(),
                    origin: origin.to_string(),
                    destination: destination.to_string(),
                    date: date.clone(),
                });
                count += 1;
            }
        }
    }
    batch
}
pub struct Quote {
    pub segments: Vec<Value>,
    pub fare: Value,
    pub reference: Option<String>,
}
fn strval<'a>(row: &'a Value, k: &str) -> &'a str {
    row[k].as_str().unwrap_or("").trim()
}
pub fn quote(item: &Value, observed: &str, now: &str, search: &Search) -> Option<Quote> {
    let price = &item["price"];
    if price["status"] != "verified" {
        return None;
    }
    let ccy = strval(price, "currency").to_ascii_uppercase();
    let amount = price["amount"]
        .as_f64()
        .or_else(|| strval(price, "amount").parse::<f64>().ok())?;
    if !amount.is_finite() || amount <= 0. || amount > 2e9 {
        return None;
    }
    let minor = (amount
        * if matches!(ccy.as_str(), "UZS" | "JPY" | "KRW") {
            1.
        } else {
            100.
        })
    .round() as i64;
    let brand = strval(item, "cabin_class");
    let fare=normalize_offer(&json!({"amount_minor":minor,"currency":ccy,"observed_at":observed,"fare_brand":if brand.is_empty(){"economy"}else{brand}}),"ignav",now).ok()?;
    DateTime::parse_from_rfc3339(observed).ok()?;
    let parts = item["outbound"]["segments"].as_array()?;
    if !(1..=5).contains(&parts.len()) {
        return None;
    }
    let mut segments: Vec<Value> = vec![];
    let mut prev = None;
    for seg in parts {
        let code = strval(seg, "marketing_carrier_code").to_ascii_uppercase();
        let mut flight = if let Some(n) = seg["flight_number"].as_u64() {
            n.to_string()
        } else {
            strval(seg, "flight_number")
                .replace([' ', '-'], "")
                .to_ascii_uppercase()
        };
        if !flight.starts_with(&code) {
            flight = format!("{code}{flight}")
        }
        let date = strval(seg, "departure_time_local").get(..10)?;
        let dep = DateTime::parse_from_rfc3339(strval(seg, "departure_time_utc")).ok()?;
        let arr = DateTime::parse_from_rfc3339(strval(seg, "arrival_time_utc")).ok()?;
        if dep >= arr || prev.is_some_and(|at| dep <= at) {
            return None;
        }
        let row=normalize_identity(&json!({"airline_code":code,"flight_number":flight,"origin":seg["departure_airport"],"destination":seg["arrival_airport"],"departure_date":date,"departure_at":seg["departure_time_utc"],"arrival_at":seg["arrival_time_utc"]}),"ignav").ok()?;
        if segments
            .last()
            .is_some_and(|prev| prev["destination"] != row["origin"])
        {
            return None;
        }
        prev = Some(arr);
        segments.push(row);
    }
    if segments[0]["origin"] != search.origin
        || segments[0]["departure_date"] != search.date
        || segments.last()?["destination"] != search.destination
    {
        return None;
    }
    Some(Quote {
        segments,
        fare,
        reference: item["ignav_id"]
            .as_str()
            .filter(|v| !v.is_empty())
            .map(|v| v.chars().take(128).collect()),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limits() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        let key = "TAS|JED|2027-01-15".to_owned();
        let plan = plan(day, 200, &BTreeMap::new(), &BTreeSet::from([key.clone()]));
        assert_eq!(plan.len(), 60);
        assert_eq!(plan[0].key, key);
        assert_eq!(
            plan.iter().map(|s| &s.key).collect::<BTreeSet<_>>().len(),
            60
        );
        assert_eq!(
            plan.iter()
                .filter(|q| q.date.as_str() < "2027-01-08")
                .count(),
            20
        )
    }
    #[test]
    fn verified_only() {
        let search = Search {
            origin: "TAS".into(),
            destination: "JED".into(),
            date: "2027-01-04".into(),
            key: String::new(),
        };
        let t = "2027-01-01T10:00:00Z";
        let mut item = json!({"price":{"status":"verified","currency":"USD","amount":"125.35"},"outbound":{"segments":[{"departure_airport":"TAS","arrival_airport":"JED","marketing_carrier_code":"HY","flight_number":"335","departure_time_local":"2027-01-04T21:00:00","departure_time_utc":"2027-01-04T16:00:00Z","arrival_time_utc":"2027-01-04T20:50:00Z"}]}});
        let q = quote(&item, t, t, &search).unwrap();
        assert_eq!(q.fare["amount_minor"], 12535);
        assert_eq!(q.fare["price_scope"], "api_observed_not_bookable");
        item["price"]["status"] = json!("unverified");
        assert!(quote(&item, t, t, &search).is_none());
    }
}
