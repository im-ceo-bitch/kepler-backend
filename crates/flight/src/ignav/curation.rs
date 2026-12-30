//! Staff-only flight discovery. Never insert discovery results into the public search cache.
use super::{normalize_itinerary, Audience};
use serde_json::{json, Value};
fn string<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("").trim()
}
fn clipped(v: &Value, k: &str, n: usize, default: &str) -> String {
    let s = string(v, k);
    if s.is_empty() {
        default.to_owned()
    } else {
        s.chars().take(n).collect()
    }
}
fn items<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v[k].as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn copy(src: &Value, target: &mut Value, keys: &[&str]) {
    for k in keys {
        if !src[*k].is_null() {
            target[*k] = src[*k].clone()
        }
    }
}
pub fn request(raw: &Value, now: i64) -> Result<Value, &'static str> {
    let normalized = crate::search_cache::search_identity(raw, now)?;
    let mut base: Value = serde_json::from_str(&normalized).map_err(|_| "INVALID_REQUEST")?;
    let count = items(&base, "legs").len();
    let mode = if raw["curation_mode"].is_null() {
        if count == 2 {
            "round_trip"
        } else {
            "outbound_one_way"
        }
    } else {
        string(raw, "curation_mode")
    };
    if !matches!(mode, "round_trip" | "outbound_one_way" | "return_one_way") {
        return Err("INVALID_CURATION_MODE");
    }
    if (count == 2) != (mode == "round_trip") {
        return Err("INVALID_CURATION_LEGS");
    }
    base["curation_mode"] = json!(mode);
    base["allow_self_transfer"] = json!(raw["allow_self_transfer"] == true);
    copy(
        raw,
        &mut base,
        &["min_carry_on_bags", "min_checked_bags", "max_price"],
    );
    for k in ["airlines_include", "airlines_exclude"] {
        let mut codes = vec![];
        for v in items(raw, k) {
            let code = v.as_str().unwrap_or_default().trim().to_ascii_uppercase();
            if !codes.contains(&code) {
                codes.push(code)
            }
        }
        if !codes.is_empty() {
            base[k] = json!(codes)
        }
    }
    for (i, leg) in items(raw, "legs").iter().enumerate() {
        let target = &mut base["legs"][i];
        copy(leg, target, &["max_stops"]);
        let mut range = json!({});
        copy(
            &leg["departure_time_range"],
            &mut range,
            &[
                "earliest_hour",
                "latest_hour",
                "arrival_earliest_hour",
                "arrival_latest_hour",
            ],
        );
        if range != json!({}) {
            target["departure_time_range"] = range
        }
    }
    Ok(base)
}
pub fn reverse(body: &Value) -> bool {
    let out = &body["legs"][0];
    let back = &body["legs"][1];
    !back.is_null() && out["destination"] == back["origin"] && back["destination"] == out["origin"]
}
/// A missing index requests a dedicated round-trip quote.
pub fn provider_body(body: &Value, index: Option<usize>, broad: bool) -> Value {
    let mut target = body["legs"][index.unwrap_or(0)].clone();
    if index.is_none() {
        let leg = &body["legs"][1];
        target["return_date"] = leg["departure_date"].clone();
        if !leg["departure_time_range"].is_null() {
            target["return_time_range"] = leg["departure_time_range"].clone()
        }
    }
    copy(
        body,
        &mut target,
        &[
            "adults",
            "children",
            "infants_in_seat",
            "infants_on_lap",
            "cabin_class",
            "min_carry_on_bags",
            "min_checked_bags",
            "max_price",
            "airlines_exclude",
            "allow_self_transfer",
            "market",
        ],
    );
    if !broad {
        copy(body, &mut target, &["airlines_include"])
    }
    target
}
pub fn sort(list: &mut [Value]) {
    list.sort_by(|a, b| {
        super::number(&a["price"]["amount"]).total_cmp(&super::number(&b["price"]["amount"]))
    })
}
pub fn candidates(
    body: &Value,
    upstream: &Value,
    index: Option<usize>,
    observed: &str,
    now: i64,
) -> Vec<Value> {
    let mut shape = json!({"cabin_class":body["cabin_class"],"legs":body["legs"]});
    if let Some(i) = index {
        shape["legs"] = json!([body["legs"][i]])
    }
    let include = items(body, "airlines_include");
    let exclude = items(body, "airlines_exclude");
    let mut selected = Vec::new();
    for (i, v) in items(upstream, "itineraries").iter().enumerate() {
        let mut raw = v.clone();
        if !raw.is_object() {
            continue;
        }
        if items(&raw, "legs").is_empty() {
            raw["legs"] = if index.is_some() {
                json!([raw["outbound"]])
            } else {
                json!([raw["outbound"], raw["inbound"]])
            }
        }
        let Some(mut candidate) = normalize_itinerary(
            &raw,
            &shape,
            observed,
            index.map_or(20_000, |k| 1000 * k) + i,
            now,
            Audience::Staff,
        ) else {
            continue;
        };
        if items(&candidate, "legs").iter().any(|leg| {
            leg["stops"] != 0
                || (!include.is_empty() && !include.contains(&leg["airline_code"]))
                || exclude.contains(&leg["airline_code"])
        }) {
            continue;
        }
        if index.is_none() {
            candidate["offer_type"] = json!("round_trip");
            candidate["journey_role"] = json!("complete");
        } else {
            candidate["offer_type"] = json!("one_way");
            candidate["journey_role"] = json!(if index == Some(1)
                || body["curation_mode"] == "return_one_way"
            {
                "return"
            } else {
                "outbound"
            });
        }
        selected.push(candidate);
    }
    sort(&mut selected);
    selected
}
pub fn pair(out: &[Value], back: &[Value], observed: &str) -> Vec<Value> {
    let mut pairs = vec![];
    for a in out.iter().take(12) {
        for b in back.iter().take(12) {
            if a["price"]["currency"] != b["price"]["currency"] {
                continue;
            }
            let verified = [a, b]
                .iter()
                .all(|v| string(&v["price"], "status").eq_ignore_ascii_case("verified"));
            let id = format!(
                "pair-{}-{}",
                clipped(a, "id", 68, ""),
                clipped(b, "id", 68, "")
            );
            let amount =
                super::number(&a["price"]["amount"]) + super::number(&b["price"]["amount"]);
            if !amount.is_finite() {
                continue;
            }
            pairs.push(json!({"id":id,"ignav_id":id,"source":"ignav","source_name":"Ignav","observed_at":observed,"fare_scope":"total_party","price":{"amount":amount,"currency":a["price"]["currency"],"status":if verified{"verified"}else{"unverified"}},"legs":[a["legs"][0],b["legs"][0]],"cabin_class":a["cabin_class"],"bags":null,"requires_self_transfer":false,"offer_type":"paired_one_way","journey_role":"complete"}))
        }
    }
    sort(&mut pairs);
    pairs.truncate(40);
    pairs
}
pub fn fingerprint(itinerary: &Value) -> String {
    let mut key = vec![
        string(itinerary, "offer_type").to_owned(),
        string(itinerary, "journey_role").to_owned(),
    ];
    for leg in items(itinerary, "legs") {
        let flight = string(leg, "flight_number")
            .split_whitespace()
            .collect::<String>()
            .to_uppercase();
        key.push(
            [
                string(leg, "airline_code"),
                &flight,
                string(leg, "origin"),
                string(leg, "destination"),
                string(leg, "departure_at"),
                string(leg, "arrival_at"),
            ]
            .join(":"),
        )
    }
    key.join("|").chars().take(1800).collect()
}
/// Normalize public metadata from physical route even when historical rows specify a stale role.
pub fn normalize(v: &Value) -> Option<Value> {
    let price = &v["price"];
    let amount = super::positive(&price["amount"]).filter(|a| *a <= 1_000_000.)?;
    let currency = string(price, "currency").to_ascii_uppercase();
    let status = clipped(price, "status", 40, "unverified").to_ascii_lowercase();
    if !crate::airport(&currency) || !matches!(status.as_str(), "verified" | "unverified") {
        return None;
    }
    let raw = items(v, "legs");
    if !(1..=2).contains(&raw.len()) {
        return None;
    }
    let legs = raw
        .iter()
        .map(crate::curated_leg)
        .collect::<Option<Vec<_>>>()?;
    let first = &legs[0];
    let observed = string(v, "observed_at");
    super::instant(observed)?;
    let id = clipped(v, "id", 180, &clipped(v, "ignav_id", 180, ""));
    if id.is_empty() {
        return None;
    }
    let (kind, role) = if legs.len() == 1 {
        let from = matches!(string(first, "origin"), "JED" | "MED");
        let to = matches!(string(first, "destination"), "JED" | "MED");
        let returning = if from != to {
            from
        } else {
            string(v, "journey_role") == "return"
        };
        ("one_way", if returning { "return" } else { "outbound" })
    } else {
        (
            if string(v, "offer_type") == "round_trip" {
                "round_trip"
            } else {
                "paired_one_way"
            },
            "complete",
        )
    };
    Some(
        json!({"id":id,"source":clipped(v,"source",40,"ignav"),"source_name":clipped(v,"source_name",80,"Ignav"),"observed_at":observed,"fare_scope":clipped(v,"fare_scope",40,"total_party"),"price":{"amount":amount,"currency":currency,"status":status},"legs":legs,"cabin_class":clipped(v,"cabin_class",40,string(first,"cabin_class")),"bags":v["bags"].as_object(),"requires_self_transfer":v["requires_self_transfer"].as_bool(),"ignav_id":clipped(v,"ignav_id",180,&id),"offer_type":kind,"journey_role":role}),
    )
}
pub fn record(body: &Value) -> Result<Value, &'static str> {
    let itinerary = normalize(&body["itinerary"]).ok_or("INVALID_CURATED_ITINERARY")?;
    let count = super::number(&body["travelerCount"]);
    if count.fract() != 0. || !(1.0..=9.0).contains(&count) {
        return Err("INVALID_TRAVELER_COUNT");
    }
    let priority = body["priority"]
        .as_f64()
        .or_else(|| body["priority"].as_str()?.parse::<f64>().ok())
        .filter(|n| n.is_finite())
        .unwrap_or(100.)
        .round()
        .clamp(0., 9999.) as u64;
    let legs = items(&itinerary, "legs");
    let mut codes = vec![];
    let mut names = vec![];
    let mut flights = vec![];
    let mut dates = vec![];
    for leg in legs {
        let code = string(leg, "airline_code");
        let name = string(leg, "airline");
        let flight = string(leg, "flight_number");
        if !code.is_empty() && !codes.contains(&code) {
            codes.push(code)
        }
        if !name.is_empty() && !names.contains(&name) {
            names.push(name)
        }
        if !flight.is_empty() {
            flights.push(flight)
        }
        let date = string(leg, "departure_at")
            .get(..10)
            .filter(|s| crate::day(s).is_some())
            .ok_or("INVALID_CURATED_DATE")?;
        dates.push(date);
    }
    Ok(
        json!({"itinerary":itinerary,"airlineCodes":codes,"airlineNames":names,"flightNumbers":flights,"outboundDate":dates[0],"inboundDate":dates.get(1),"travelerCount":count as u64,"priority":priority,"published":u8::from(body.get("published").is_none()||body["published"]==true),"fingerprint":fingerprint(&itinerary)}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    fn body() -> Value {
        json!({"adults":2,"legs":[{"origin":"tas","destination":"jed","departure_date":"2099-03-01","max_stops":0,"departure_time_range":{"earliest_hour":3,"private":true}}],"airlines_include":["hy","HY"],"min_checked_bags":1})
    }
    fn upstream() -> Value {
        json!({"itineraries":[{"price":{"amount":400,"currency":"USD","status":"unverified"},"ignav_id":"fa","outbound":{"segments":[{"departure_airport":"TAS","arrival_airport":"JED","marketing_carrier_code":"HY","flight_number":"335","departure_time_utc":"2099-03-01T10:00:00Z","arrival_time_utc":"2099-03-01T15:00:00Z"}]}}]})
    }
    #[test]
    fn filters_and_staff_only_prices() {
        let mut raw = body();
        let b = request(&raw, 0).unwrap();
        let narrow = provider_body(&b, Some(0), false);
        assert_eq!(narrow["origin"], "TAS");
        assert_eq!(narrow["airlines_include"], json!(["HY"]));
        assert_eq!(narrow["departure_time_range"], json!({"earliest_hour":3}));
        assert!(provider_body(&b, Some(0), true)
            .get("airlines_include")
            .is_none());
        let mut input = upstream();
        let observed = "2098-03-01T03:00:00Z";
        let candidates = candidates(&b, &input, Some(0), observed, 0);
        assert_eq!(candidates.len(), 1);
        let one = &mut input["itineraries"][0];
        one["legs"] = json!([one["outbound"]]);
        let public = super::super::response(&b, &input, observed, 0).unwrap();
        assert_eq!(public["itineraries"], json!([]));
        let mut selection =
            json!({"itinerary":candidates[0],"travelerCount":2,"priority":-2,"published":false});
        let row = record(&selection).unwrap();
        assert_eq!(row["priority"], 0);
        assert_eq!(row["published"], 0);
        selection["itinerary"]["id"] = json!("new-id");
        assert_eq!(
            record(&selection).unwrap()["fingerprint"],
            row["fingerprint"]
        );
        selection["itinerary"]["legs"][0]["stops"] = json!(1);
        assert!(record(&selection).is_err());
        raw["curation_mode"] = json!("round_trip");
        assert_eq!(request(&raw, 0), Err("INVALID_CURATION_LEGS"));
    }
    #[test]
    fn open_jaw_and_pair() {
        let mut raw = body();
        raw["legs"]
            .as_array_mut()
            .unwrap()
            .push(json!({"origin":"MED","destination":"TAS","departure_date":"2099-03-05"}));
        let b = request(&raw, 0).unwrap();
        assert!(!reverse(&b));
        raw["legs"][1]["origin"] = json!("JED");
        assert!(reverse(&request(&raw, 0).unwrap()));
        let a = candidates(&b, &upstream(), Some(0), "2098-03-01T03:00:00Z", 0);
        let mut back = a.clone();
        back[0]["price"]["currency"] = json!("EUR");
        assert!(pair(&a, &back, "").is_empty());
        back[0]["price"]["currency"] = json!("USD");
        let pair = pair(&a, &back, "");
        assert_eq!(pair[0]["price"]["amount"], 800.0);
        assert_eq!(pair[0]["price"]["status"], "unverified");
    }
}
