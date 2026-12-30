//! Search the airports supplied by iOS AirportMapBootstrapCatalog. The public
//! board is a partial projection of collected FlightHub schedules, never bookings.
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Value};
use std::sync::LazyLock;

static AIRPORTS: LazyLock<Vec<Value>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("airports.json"))
        .expect("validated bundled airport catalogue")
});
fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}
pub fn search(q: &str, limit: usize) -> Vec<Value> {
    let q = q.trim().to_lowercase();
    if q.is_empty() || q.len() > 256 {
        return vec![];
    }
    let mut rows = vec![];
    for row in AIRPORTS.iter() {
        let values = ["iata", "icao", "city", "name", "country", "countryCode"]
            .into_iter()
            .map(|key| text(row, key))
            .chain(
                row["aliases"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str),
            );
        let rank = values
            .enumerate()
            .filter_map(|(idx, s)| {
                let s = s.to_lowercase();
                if s == q {
                    Some(if idx <= 1 { 0 } else { 1 })
                } else if s.starts_with(&q) {
                    Some(2)
                } else if s.contains(&q) {
                    Some(3)
                } else {
                    None
                }
            })
            .min();
        if let Some(rank) = rank {
            rows.push((
                rank,
                std::cmp::Reverse(row["score"].as_u64().unwrap_or(0)),
                row,
            ))
        }
    }
    rows.sort_by_key(|&(rank, score, row)| (rank, score, text(row, "iata")));
    rows.into_iter()
        .take(limit.clamp(1, 12))
        .map(|(_, _, r)| r.clone())
        .collect()
}

fn instant(s: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.timestamp_millis())
}
fn iso(ms: i64) -> Option<String> {
    DateTime::<Utc>::from_timestamp_millis(ms).map(|d| d.to_rfc3339_opts(SecondsFormat::Secs, true))
}
fn movement(code: &str, at: Option<i64>) -> Value {
    json!({"airport":code,"scheduled":{"utc":at.and_then(iso)},"revised":{},"actual":{}})
}
pub fn board(code: &str, rows: &[Value], now: i64) -> Value {
    let start = now - 6 * 3_600_000;
    let end = now + 18 * 3_600_000;
    let mut flights = vec![];
    let mut directions = std::collections::BTreeSet::new();
    let mut oldest = now + 60_000;
    for r in rows {
        let origin = text(r, "origin");
        let dest = text(r, "destination");
        let id = text(r, "flight_key");
        let n = text(r, "flight_number").trim();
        let carrier = text(r, "airline_code");
        if id.is_empty()
            || n.is_empty()
            || origin == dest
            || !super::airport(origin)
            || !super::airport(dest)
        {
            continue;
        }
        let dep = instant(text(r, "departure_at"));
        let arr = instant(text(r, "arrival_at"));
        if dep.zip(arr).is_some_and(|(d, a)| a <= d) {
            continue;
        }
        let (direction, at) = if origin == code {
            ("departure", dep)
        } else if dest == code {
            ("arrival", arr)
        } else {
            continue;
        };
        let Some(at) = at.filter(|v| (start..=end).contains(v)) else {
            continue;
        };
        let Some(observed) = instant(text(r, "schedule_observed_at"))
            .filter(|v| (-60_000..=86_400_000).contains(&(now - v)))
        else {
            continue;
        };
        let operational = instant(text(r, "operational_observed_at"))
            .filter(|v| (-60_000..=1_800_000).contains(&(now - v)));
        let number = if n.bytes().all(|b| b.is_ascii_digit()) {
            format!("{carrier}{n}")
        } else {
            n.to_owned()
        };
        oldest = oldest.min(observed);
        directions.insert(direction);
        flights.push((at,json!({
            "id":id,"number":number,"direction":direction,"airlineCode":carrier,
            "departure":movement(origin,dep),"arrival":movement(dest,arr),
            "status":operational.map(|_|&r["operational_status"]),"updatedAt":operational.and_then(iso)
        })));
    }
    if flights.is_empty() {
        return json!({"airport":code,"board":null,"reason":"provider_error","source":"flight_hub","allowOffline":true});
    }
    flights.sort_by_key(|(at, _)| *at);
    let rows = flights
        .into_iter()
        .take(3000)
        .map(|(_, r)| r)
        .collect::<Vec<_>>();
    json!({"airport":code,"board":{"rows":rows,"availableDirections":directions,"partial":true},
        "windowStart":iso(start),"windowEnd":iso(end),"observedAt":iso(oldest),"source":"flight_hub",
        "stale":now-oldest>600_000,"allowOffline":true})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalogue_matches_cyrillic_iata_and_icao() {
        assert_eq!(search(" Самар ", 1)[0]["iata"], "SKD");
        assert_eq!(search("uttT", 1)[0]["iata"], "TAS");
        assert_eq!(search("JED", 1)[0]["countryCode"], "SA");
        assert_eq!(search("airport", 250).len(), 12);
        assert_eq!(
            AIRPORTS
                .iter()
                .map(|r| text(r, "iata"))
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            AIRPORTS.len()
        );
        assert!(search("", 2).is_empty())
    }
    #[test]
    fn board_uses_only_the_requested_airport_and_true_observation_times() {
        let now = instant("2026-01-02T12:00:00Z").unwrap();
        let mut r = json!({"flight_key":"HY|1|TAS|JED|2026-01-02","flight_number":"1","airline_code":"HY","origin":"TAS","destination":"JED",
             "departure_at":"2026-01-02T14:00:00+05:00","arrival_at":"2026-01-02T15:00:00+03:00",
             "schedule_observed_at":"2026-01-02T10:00:00Z","operational_observed_at":"2026-01-01T11:00:00Z","operational_status":"Boarding","cost":1});
        let res = board("JED", std::slice::from_ref(&r), now);
        assert_eq!(res["board"]["rows"][0]["direction"], "arrival");
        assert_eq!(
            res["board"]["rows"][0]["arrival"]["scheduled"]["utc"],
            "2026-01-02T12:00:00Z"
        );
        assert_eq!(res["board"]["rows"][0]["number"], "HY1");
        assert!(res["board"]["rows"][0]["status"].is_null());
        assert!(res["board"]["rows"][0].get("cost").is_none());
        assert_eq!(res["stale"], true);
        assert_eq!(res["board"]["partial"], true);
        assert!(board("MED", std::slice::from_ref(&r), now)["board"].is_null());
        r["schedule_observed_at"] = json!("2026-01-01T11:00:00Z");
        assert!(board("TAS", &[r], now)["board"].is_null());
    }
}
