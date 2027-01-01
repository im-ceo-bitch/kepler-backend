//! Consent-scoped projection shared by recipient cards, scheduled events,
//! notifications and reusable package parameters. The caller must first
//! authorize the session, invitation, trip, expiry and specific operation.
use chrono::{DateTime, NaiveDate, SecondsFormat};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn field<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or("").trim()
}

fn airport(text: &str) -> Option<&str> {
    (text.len() == 3 && text.bytes().all(|b| b.is_ascii_uppercase())).then_some(text)
}

/// Hotel and carrier display names only. Reject URLs, contacts, token-like
/// strings and malformed names rather than passing through arbitrary labels.
fn display_name(name: &str) -> Option<&str> {
    let ok = (2..=80).contains(&name.chars().count())
        && name.chars().any(char::is_alphabetic)
        && name.chars().all(|c| {
            c.is_alphabetic()
                || c.is_ascii_digit()
                || matches!(c, ' ' | '\'' | '’' | '-' | '&' | '(' | ')' | '·')
        })
        && name.chars().filter(|c| c.is_ascii_digit()).count() <= 3
        && name
            .split_whitespace()
            .all(|word| word.chars().count() <= 28)
        && !name.to_ascii_uppercase().contains("IUM-");
    ok.then_some(name)
}

fn flight_number(raw: &str) -> Option<String> {
    let mut parts = vec![];
    for part in raw.split(['·', ',', '/']) {
        let text = part.trim().replace(' ', "").to_ascii_uppercase();
        if parts.len() == 4
            || !(3..=8).contains(&text.len())
            || !text.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            return None;
        }
        let valid = (2..=3).any(|offset| {
            let prefix = &text[..offset];
            let tail = &text[offset..];
            let digits = tail
                .strip_suffix(|ch: char| ch.is_ascii_alphabetic())
                .unwrap_or(tail);
            prefix.bytes().any(|b| b.is_ascii_alphabetic())
                && (1..=4).contains(&digits.len())
                && digits.bytes().all(|b| b.is_ascii_digit())
        });
        if !valid {
            return None;
        }
        parts.push(text);
    }
    Some(parts.join(" · "))
}

fn timestamp(raw: &str) -> Option<String> {
    let date = DateTime::parse_from_rfc3339(raw).ok()?;
    Some(date.to_rfc3339_opts(SecondsFormat::Secs, true))
}

fn leg(src: &Value, direction: &str, route: bool, template: bool, verified: bool) -> Option<Value> {
    let mut item = json!({"direction":direction});
    if let Some(v) = display_name(field(src, "airline")) {
        item["airline"] = json!(v);
    }
    if let Some(v) = flight_number(field(src, "flightNumber"))
        .or_else(|| flight_number(field(src, "flightNumbers")))
    {
        item["number"] = json!(v);
    }
    if route {
        for key in ["origin", "destination"] {
            if let Some(iata) = airport(field(src, key)) {
                item[key] = json!(iata)
            }
        }
        if !template {
            for key in ["departureAt", "arrivalAt"] {
                if let Some(date) = timestamp(field(src, key)) {
                    item[key] = json!(date)
                }
            }
        }
    }
    if verified && !template {
        let status = field(src, "status").to_ascii_lowercase();
        if let Some(at) = timestamp(field(src, "updatedAt")) {
            if matches!(
                status.as_str(),
                "scheduled"
                    | "boarding"
                    | "departed"
                    | "enroute"
                    | "active"
                    | "delayed"
                    | "arrived"
                    | "landed"
                    | "cancelled"
                    | "canceled"
                    | "diverted"
                    | "expected"
                    | "approaching"
                    | "canceleduncertain"
                    | "inair"
            ) {
                item["status"] = json!(status);
                item["updatedAt"] = json!(at);
            }
        }
    }
    (item.as_object()?.len() > 1).then_some(item)
}

fn usd_cents(value: &Value) -> Option<i64> {
    let amount = value.as_f64()?;
    if !(0.0..=250000.0).contains(&amount) {
        return None;
    }
    let cents = amount * 100.0;
    ((cents.round() - cents).abs() < 0.000001).then_some(cents.round() as i64)
}

fn cents(row: &Value) -> Option<i64> {
    let value = row["total_cents"].as_f64()?;
    (value.fract() == 0.0 && (1.0..=25_000_000.0).contains(&value)).then_some(value as i64)
}

/// A route discloses calendar dates. Export only the bounded difference
/// between those dates, independent of timezone or room occupancy.
fn trip_nights(row: &Value) -> Option<i64> {
    let date = |key: &str| {
        let raw = row[key].as_str()?;
        if raw.len() != 10 {
            return None;
        }
        NaiveDate::parse_from_str(raw, "%Y-%m-%d").ok()
    };
    let nights = (date("end_date")? - date("start_date")?).num_days();
    (1..=120).contains(&nights).then_some(nights)
}

// Revalidated hotel offers use one component per room and meal. The room
// key never crosses the boundary, even when meal prices may be shared.
fn room_meal(code: &str) -> bool {
    code.strip_prefix("meal_makkah_")
        .or_else(|| code.strip_prefix("meal_madinah_"))
        .and_then(|v| v.rsplit_once('_'))
        .is_some_and(|(room, meal)| {
            (1..=180).contains(&room.len())
                && !room.chars().any(char::is_control)
                && matches!(meal, "breakfast" | "lunch" | "dinner")
        })
}

fn category(code: &str) -> Option<&'static str> {
    match code {
        "flight" | "flight_outbound" | "flight_inbound" | "flight_return" | "flight_roundtrip" => {
            Some("flights")
        }
        "makkah_hotel" | "madinah_hotel" => Some("hotels"),
        "transfers" | "haramain_train_addon" | "vip_transfer_upgrade" => Some("transfers"),
        "guide" | "accompaniment" => Some("guide"),
        "visa" | "insurance" | "meals" | "esim" | "ziyarat_makkah" | "ziyarat_madinah" => {
            Some("extras")
        }
        key if room_meal(key) => Some("extras"),
        _ => None,
    }
}

/// Only the customer-facing, sealed USD breakdown is eligible. Never expose
/// quote labels, supplier prices, per-person amounts, payment or margin data.
fn breakdown(summary: &Value, total: i64, allowed: &impl Fn(&str) -> bool) -> Option<Value> {
    if summary["version"] != "trip-summary-v2"
        || summary["currency"] != "USD"
        || usd_cents(&summary["totalUsd"])? != total
    {
        return None;
    }
    let mut seen = BTreeSet::new();
    let mut totals = BTreeMap::new();
    let mut sum = 0;
    for entry in summary["components"].as_array()? {
        let key = field(entry, "code");
        if !seen.insert(key) {
            return None;
        }
        let amount = usd_cents(&entry["amountUsd"])?;
        if amount == 0 {
            continue;
        }
        let group = category(key)?;
        sum += amount;
        if sum > total {
            return None;
        }
        *totals.entry(group).or_insert(0i64) += amount;
    }
    if totals.is_empty() || usd_cents(&summary["servicesSubtotalUsd"])? != sum {
        return None;
    }
    // Choose masks from the original categories, never from the displayed
    // subset. Otherwise changing a second permission could unmask the first
    // group's complement and reveal its cost by subtraction.
    let priority = ["extras", "transfers", "guide", "hotels", "flights"];
    let anchor = |except: &str| {
        priority
            .iter()
            .copied()
            .find(|k| *k != except && totals.contains_key(k))
    };
    let mut masked = BTreeSet::new();
    if !allowed("total") {
        if let Some(group) = anchor("") {
            masked.insert(group);
        }
    } else {
        for group in totals.keys().filter(|k| !allowed(k)) {
            if let Some(companion) = anchor(group) {
                masked.insert(companion);
            }
        }
    }
    let result: Vec<Value> = totals
        .iter()
        .filter(|(code, _)| allowed(code) && !masked.contains(*code))
        .map(|(code, amount)| json!({"code":code,"amountCents":amount}))
        .collect();
    (!result.is_empty()).then(|| json!(result))
}

/// Zone of the event, not of the viewer. Missing airport coverage must not
/// silently turn a timestamp into an assertion of a local time zone.
fn zone(iata: &str) -> Option<&'static str> {
    Some(match iata {
        "JED" | "MED" | "RUH" | "DMM" | "TIF" | "ULH" | "YNB" => "Asia/Riyadh",
        "TAS" | "NMA" | "FEG" | "AZN" => "Asia/Tashkent",
        "SKD" | "BHK" | "UGC" | "NCU" | "NVI" | "KSQ" | "TMJ" => "Asia/Samarkand",
        "FRU" | "OSS" => "Asia/Bishkek",
        "DYU" | "LBD" => "Asia/Dushanbe",
        "ALA" | "NQZ" | "CIT" => "Asia/Almaty",
        "ASB" => "Asia/Ashgabat",
        "DXB" | "AUH" | "SHJ" => "Asia/Dubai",
        "DOH" => "Asia/Qatar",
        "IST" | "SAW" => "Europe/Istanbul",
        "SVO" | "VKO" | "DME" | "LED" | "KZN" => "Europe/Moscow",
        _ => return None,
    })
}

fn events(
    details: &Value,
    source: &Value,
    data: &Value,
    now: i64,
    allowed: &impl Fn(&str) -> bool,
) -> Value {
    if !allowed("route") {
        return json!([]);
    }
    let mut list = Vec::new();
    let mut add = |kind: &str, raw: &str, src: &str, leg: &str, zone: Option<&str>| {
        let Ok(parsed) = DateTime::parse_from_rfc3339(raw) else {
            return;
        };
        let time = parsed.timestamp_millis();
        let past = time <= now;
        // A future-dated source observation can never be a confirmation.
        if (!past && src != "schedule") || !allowed(if past { "pastEvents" } else { "nextEvents" })
        {
            return;
        }
        let at = parsed.to_rfc3339_opts(SecondsFormat::Secs, true);
        let phase = if past { "past" } else { "next" };
        let mut event = json!({"kind":kind,"at":at,"phase":phase,"source":src});
        if !leg.is_empty() {
            event["leg"] = json!(leg);
        }
        if let Some(zone) = zone {
            event["zone"] = json!(zone);
        }
        list.push((time, event));
    };
    if let Some(flights) = details["flights"].as_array() {
        for flight in flights {
            let leg = field(flight, "direction");
            let origin = zone(field(flight, "origin"));
            let destination = zone(field(flight, "destination"));
            let status = field(flight, "status");
            // Only the verified leg can describe a carrier observation. Its
            // timestamp belongs to a report, not the traveller or aircraft.
            let carrier = &data["verified"][leg];
            let at = carrier["observedAt"]
                .as_str()
                .unwrap_or_else(|| field(flight, "updatedAt"));
            let confirmed = carrier.is_object()
                && DateTime::parse_from_rfc3339(at)
                    .is_ok_and(|time| time.timestamp_millis() <= now);
            let arrived = confirmed && matches!(status, "landed" | "arrived");
            let departed =
                arrived || (confirmed && matches!(status, "departed" | "enroute" | "inair"));
            // A leg can land early. A next-events-only viewer should not
            // receive a reminder for a movement already confirmed.
            if !confirmed || !matches!(status, "cancelled" | "canceled" | "diverted") {
                for (kind, key, zone, done) in [
                    ("departure", "departureAt", origin, departed),
                    ("arrival", "arrivalAt", destination, arrived),
                ] {
                    let raw = field(flight, key);
                    if !done
                        || DateTime::parse_from_rfc3339(raw)
                            .is_ok_and(|t| t.timestamp_millis() <= now)
                    {
                        add(kind, raw, "schedule", leg, zone);
                    }
                }
            }
            if !carrier.is_object() {
                continue;
            }
            match status {
                "landed" | "arrived" => add("landed", at, "carrier", leg, destination),
                "departed" | "enroute" | "inair" => add("departed", at, "carrier", leg, origin),
                _ => {}
            }
            add(
                "scheduleChanged",
                field(carrier, "changedAt"),
                "change",
                leg,
                origin,
            );
        }
    }
    if let Some(hotels) = details["hotels"].as_array() {
        for hotel in hotels {
            let city = field(hotel, "city");
            let stay = &source["stay"];
            add(
                "checkIn",
                field(stay, &format!("{city}CheckIn")),
                "schedule",
                city,
                Some("Asia/Riyadh"),
            );
            add(
                "checkOut",
                field(stay, &format!("{city}CheckOut")),
                "schedule",
                city,
                Some("Asia/Riyadh"),
            );
        }
    }
    if allowed("transfers") {
        add(
            "transfer",
            field(data, "transferAt"),
            "schedule",
            "",
            Some("Asia/Riyadh"),
        );
    }
    list.sort_by_key(|e| e.0);
    Value::Array(list.into_iter().map(|e| e.1).collect())
}

pub fn project(data: &Value, rights: &[String], now: i64, action: &str) -> Value {
    let allowed = |key: &str| rights.iter().any(|r| r == key);
    let recap = action == "summary";
    if recap && !allowed("summary") {
        return json!({});
    }
    let template = action == "template" || recap;
    let event_only = matches!(action, "events" | "notifications");
    if action == "notifications" && !allowed("notifications") {
        return json!([]);
    }
    if action == "template" && !allowed("saveTemplate") && !allowed("repeatTrip") {
        return json!({});
    }
    if !matches!(
        action,
        "item" | "template" | "events" | "notifications" | "summary"
    ) {
        return json!({});
    }
    let mut output = json!({});
    let route = allowed("route");
    if route && !event_only {
        let codes: Vec<_> = ["origin_code", "outbound_destination", "return_origin"]
            .into_iter()
            .filter_map(|key| airport(field(data, key)))
            .collect();
        if codes.len() == 3 {
            output["route"] = json!(codes);
            if action == "template" {
                if let Some(nights) = trip_nights(data) {
                    output["nights"] = json!(nights);
                }
            }
        }
    }
    let snapshot = data["snapshot_data"]
        .as_str()
        .or_else(|| data["nested_data"].as_str());
    let b: Value = snapshot
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or(Value::Null);
    if allowed("flights") {
        let mut flights = Vec::new();
        for direction in ["outbound", "inbound"] {
            let confirmed = &data["verified"][direction];
            let verified = confirmed.is_object();
            let src = if verified { confirmed } else { &b[direction] };
            if let Some(item) = leg(src, direction, route, template, verified) {
                flights.push(item)
            }
        }
        if !flights.is_empty() {
            output["flights"] = json!(flights);
        }
    }
    if allowed("hotels") {
        let mut hotels = Vec::new();
        for city in ["makkah", "madinah"] {
            let Some(name) = display_name(field(data, &format!("{city}_hotel"))) else {
                continue;
            };
            let nights = b["stay"][format!("{city}Nights")].as_i64();
            if nights == Some(0) {
                continue;
            }
            let mut entry = json!({"city":city,"name":name});
            if route {
                if let Some(n) = nights.filter(|n| (1..=120).contains(n)) {
                    entry["nights"] = json!(n);
                }
            }
            hotels.push(entry);
        }
        if !hotels.is_empty() {
            output["hotels"] = json!(hotels);
        }
    }
    if !template && (allowed("pastEvents") || allowed("nextEvents")) {
        let list = events(&output, &b, data, now, &allowed);
        if event_only {
            return list;
        }
        if list.as_array().is_some_and(|v| !v.is_empty()) {
            output["events"] = list;
        }
    }
    if event_only {
        return json!([]);
    }
    let services = &b["services"];
    let customization = &b["customization"];
    let has = |code: &str| {
        services
            .as_array()
            .is_some_and(|v| v.iter().any(|k| k == code))
    };
    let summary = &b["pricing"];
    let priced = |code: &str| {
        summary["version"] == "trip-summary-v2"
            && summary["components"]
                .as_array()
                .is_some_and(|rows| rows.iter().any(|row| row["code"] == code))
    };
    if allowed("transfers") {
        let mut transfers = vec![];
        if has("transfer") || has("transfers") || priced("transfers") {
            transfers.push("transfer")
        }
        if has("haramain") || priced("haramain_train_addon") {
            transfers.push("haramain")
        }
        if priced("vip_transfer_upgrade") {
            transfers.push("vip")
        }
        if !transfers.is_empty() {
            output["transfers"] = json!(transfers);
        }
    }
    if allowed("guide") {
        if let Some(value) = customization["accompaniment"].as_bool() {
            output["guide"] = json!(value)
        } else if has("guide") || has("accompaniment") || priced("accompaniment") {
            output["guide"] = json!(true)
        }
    }
    if allowed("extras") {
        let extras: Vec<_> = ["visa", "meals", "esim", "ziyaratMakkah", "ziyaratMadinah"]
            .into_iter()
            .filter(|k| {
                customization[*k].as_bool().unwrap_or_else(|| {
                    has(k)
                        || (*k == "meals"
                            && summary["version"] == "trip-summary-v2"
                            && summary["components"].as_array().is_some_and(|rows| {
                                rows.iter().any(|row| room_meal(field(row, "code")))
                            }))
                })
            })
            .collect();
        if !extras.is_empty() {
            output["extras"] = json!(extras);
        }
    }
    if !template {
        if let Some(total) = cents(data) {
            if allowed("total") {
                output["totalCents"] = json!(total)
            }
            if allowed("breakdown") {
                if let Some(lines) = breakdown(summary, total, &allowed) {
                    output["breakdown"] = lines;
                }
            }
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_735_689_600_000; // 2025-01-01 UTC
    const ALL: &[&str] = &[
        "flights",
        "hotels",
        "route",
        "transfers",
        "guide",
        "extras",
        "breakdown",
        "total",
        "saveTemplate",
        "pastEvents",
        "nextEvents",
        "notifications",
    ];
    fn sample() -> Value {
        let payload = json!({
            "outbound":{"airline":"Air Arabia","flightNumbers":"G9 412 · G9 10","origin":"TAS","destination":"JED","departureAt":"2024-12-31T23:00:00Z","arrivalAt":"2025-01-01T04:15:00Z","ticket":"SECRET"},
            "inbound":{"flightNumber":"XY101","status":"landed","updatedAt":"2024-12-31T14:00:00Z"},
            "stay":{"makkahNights":5,"madinahNights":0,"makkahCheckOut":"2025-01-05T16:00:00+03:00"},
            "customization":{"accompaniment":true,"preferredGuideID":"SECRET","esim":true},
            "services":["transfer","visa","SECRET"],
            "pricing":{"version":"trip-summary-v2","currency":"USD","totalUsd":1000,"servicesSubtotalUsd":900,
                "components":[{"code":"flight","amountUsd":650,"supplierCostUsd":0.01,"label":"SECRET"},{"code":"makkah_hotel","amountUsd":240},{"code":"transfers","amountUsd":10}]},
            "name":"SECRET","private_note":"SECRET","location":{"latitude":1,"longitude":1}
        });
        json!({"id":"SECRET","snapshot_data":payload.to_string(),"total_cents":100000,"makkah_hotel":"Dar Al Tawhid","madinah_hotel":"SECRET","origin_code":"TAS","outbound_destination":"JED","return_origin":"MED"})
    }
    fn read(v: &Value, rights: &[&str], op: &str) -> Value {
        let out = project(
            v,
            &rights.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            NOW,
            op,
        );
        assert!(!out.to_string().contains("SECRET"));
        out
    }
    #[test]
    fn activity_requires_both_event_and_component_rights() {
        let v = sample();
        assert_eq!(
            read(&v, &["pastEvents", "nextEvents", "route"], "events"),
            json!([])
        );
        assert_eq!(
            read(&v, &["pastEvents", "nextEvents", "flights"], "events"),
            json!([])
        );
        assert_eq!(
            read(&v, &["pastEvents", "flights", "route"], "events"),
            json!([{"kind":"departure","phase":"past","zone":"Asia/Tashkent","leg":"outbound","source":"schedule","at":"2024-12-31T23:00:00Z"}])
        );
        assert_eq!(
            read(&v, &["nextEvents", "flights", "route"], "events"),
            json!([{"kind":"arrival","phase":"next","zone":"Asia/Riyadh","leg":"outbound","source":"schedule","at":"2025-01-01T04:15:00Z"}])
        );
        assert_eq!(
            read(&v, &["nextEvents", "hotels", "route"], "notifications"),
            json!([])
        );
        assert_eq!(
            read(
                &v,
                &["nextEvents", "hotels", "route", "notifications"],
                "notifications"
            ),
            json!([{"kind":"checkOut","phase":"next","zone":"Asia/Riyadh","leg":"makkah","source":"schedule","at":"2025-01-05T16:00:00+03:00"}])
        );
    }
    #[test]
    fn no_implicit_rights_or_location_from_payload() {
        let v = sample();
        assert_eq!(
            read(
                &v,
                &["location", "battery", "status", "history", "signals"],
                "item"
            ),
            json!({})
        );
        assert_eq!(
            read(&v, &["hotels"], "item"),
            json!({"hotels":[{"city":"makkah","name":"Dar Al Tawhid"}]})
        );
        assert_eq!(
            read(&v, &["flights"], "item"),
            json!({"flights":[{"direction":"outbound","airline":"Air Arabia","number":"G9412 · G910"},{"direction":"inbound","number":"XY101"}]})
        );
        let t = read(&v, ALL, "template");
        assert_eq!(t["guide"], true);
        assert_eq!(t["extras"], json!(["visa", "esim"]));
        assert_eq!(t["transfers"], json!(["transfer"]));
        assert_eq!(t["hotels"][0]["nights"], 5);
        for key in [
            "cost",
            "Cents",
            "events",
            "departureAt",
            "arrivalAt",
            "status",
            "location",
            "2025",
            "100000",
        ] {
            assert!(!t.to_string().contains(key));
        }
        assert_eq!(read(&v, &["total", "flights"], "template"), json!({}));
        assert_eq!(
            read(&v, &["repeatTrip", "guide"], "template"),
            json!({"guide":true})
        );
    }
    #[test]
    fn restrict_prices_before_serialization() {
        let v = sample();
        assert_eq!(read(&v, &["total"], "item"), json!({"totalCents":100000}));
        assert_eq!(read(&v, &["breakdown"], "item"), json!({}));
        let out = read(&v, &["flights", "hotels", "transfers", "breakdown"], "item");
        assert!(!out.to_string().contains("100000"));
        assert_eq!(
            out["breakdown"],
            json!([{"code":"flights","amountCents":65000},{"code":"hotels","amountCents":24000}])
        );
        let restricted = read(&v, &["transfers", "breakdown"], "item");
        assert!(restricted.get("breakdown").is_none());
        assert_eq!(
            read(&v, ALL, "item")["breakdown"].as_array().unwrap().len(),
            3
        );
        let partial = read(&v, &["transfers", "flights", "total", "breakdown"], "item");
        assert_eq!(partial["breakdown"].as_array().unwrap().len(), 1);
        let mut corrupt = v;
        corrupt["total_cents"] = json!(500);
        assert!(read(&corrupt, ALL, "item").get("breakdown").is_none());
    }
    #[test]
    fn distrust_free_text_and_only_accept_verified_status() {
        let mut row = sample();
        row["verified"] = json!({"outbound":{"airline":"Air Arabia","flightNumber":"G9700","status":"Delayed","updatedAt":"2025-01-01T00:00:00Z","departureAt":"malformed","origin":"TAS","destination":"not IATA","ticket":"SECRET"}});
        let out = read(&row, &["flights"], "item");
        assert_eq!(
            out["flights"][0],
            json!({"airline":"Air Arabia","number":"G9700","direction":"outbound","status":"delayed","updatedAt":"2025-01-01T00:00:00Z"})
        );
        row["snapshot_data"] = json!("Not JSON");
        row["verified"]["outbound"] = json!({"airline":"user@website.com","flightNumber":"SECRET","status":"SECRET","origin":"TAS","updatedAt":"2025-01-01T00:00:00Z"});
        row["makkah_hotel"] = json!("+998999999999");
        row["madinah_hotel"] = json!("IUM-2099-XYZ");
        assert_eq!(
            read(&row, &["flights", "hotels", "guide", "extras"], "item"),
            json!({})
        );
    }

    #[test]
    fn verified_early_landing_prevents_obsolete_reminders_without_history_access() {
        let mut row = sample();
        row["verified"] = json!({"outbound":{"status":"arrived","flightNumber":"HY333","origin":"TAS",
          "destination":"JED","departureAt":"2024-12-31T22:00:00Z","arrivalAt":"2025-01-01T00:30:00Z",
          "observedAt":"2024-12-31T23:58:00Z","updatedAt":"2024-12-31T23:59:00Z",
          "changedAt":"2024-12-30T21:00:00Z"}});
        let rights = ["flights", "route", "nextEvents", "notifications"];
        assert_eq!(read(&row, &rights, "notifications"), json!([]));
        let observed = read(&row, &["flights", "route", "pastEvents"], "events");
        assert_eq!(observed[0]["kind"], "scheduleChanged");
        assert_eq!(observed[1]["kind"], "departure");
        assert_eq!(
            observed[2],
            json!({"kind":"landed","leg":"outbound","zone":"Asia/Riyadh",
          "at":"2024-12-31T23:58:00Z","phase":"past","source":"carrier"})
        );
        row["verified"]["outbound"]["observedAt"] = json!("2099-01-01T00:00:00Z");
        assert_eq!(read(&row, &rights, "events")[0]["kind"], "arrival");
        assert_eq!(
            read(&row, &["route", "flights", "pastEvents"], "events")
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn summaries_never_contain_live_fields() {
        let row = sample();
        assert_eq!(read(&row, ALL, "summary"), json!({}));
        assert_eq!(
            read(
                &row,
                &["summary", "hotels", "total", "pastEvents", "signals"],
                "summary"
            ),
            json!({"hotels":[{"name":"Dar Al Tawhid","city":"makkah"}]})
        );
        let mut all = ALL.to_vec();
        all.push("summary");
        let summary = read(&row, &all, "summary");
        assert!(summary.get("flights").is_some());
        assert_eq!(summary, read(&row, &all, "template"));
    }

    #[test]
    fn every_booking_right_subset_is_closed_across_surfaces() {
        let mut row = sample();
        row["verified"] = json!({"outbound":{"airline":"Uzbekistan Airways","flightNumber":"HY333","status":"Landed","departureAt":"2024-12-31T20:00:00Z","arrivalAt":"2024-12-31T23:00:00Z","updatedAt":"2024-12-31T23:00:00Z"}});
        // Exercise every combination, including unusual grants with no
        // component or route right, and no implicit defaults.
        for mask in 0..(1usize << ALL.len()) {
            let rights: Vec<_> = ALL
                .iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(_, s)| *s)
                .collect();
            let has = |name: &str| rights.contains(&name);
            let details = read(&row, &rights, "item");
            let t = read(&row, &rights, "template");
            let events = read(&row, &rights, "events");
            let push = read(&row, &rights, "notifications");
            for k in ["flights", "hotels", "route", "transfers", "guide", "extras"] {
                assert_eq!(details.get(k).is_some(), has(k));
                assert_eq!(t.get(k).is_some(), has("saveTemplate") && has(k));
            }
            assert_eq!(details.get("totalCents").is_some(), has("total"));
            if let Some(prices) = details["breakdown"].as_array() {
                assert!(has("breakdown"));
                assert!(prices.iter().all(|p| has(field(p, "code"))));
                if !has("total") {
                    assert!(prices.len() < 3)
                }
            }
            if !has("route") {
                assert!(details["flights"][0].get("departureAt").is_none());
                assert!(details["hotels"][0].get("nights").is_none());
                assert_eq!(events, json!([]))
            }
            assert!(t.as_object().unwrap().keys().all(|k| matches!(
                k.as_str(),
                "flights" | "hotels" | "route" | "transfers" | "guide" | "extras"
            )));
            assert!(
                t["flights"][0].get("updatedAt").is_none()
                    && t["flights"][0].get("status").is_none()
            );
            assert_eq!(
                events.as_array().unwrap().as_slice(),
                details["events"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or(&[])
            );
            if has("notifications") {
                assert_eq!(push, events)
            } else {
                assert_eq!(push, json!([]))
            }
            for event in events.as_array().unwrap() {
                assert!(event.as_object().unwrap().keys().all(|k| matches!(
                    k.as_str(),
                    "kind" | "at" | "phase" | "source" | "zone" | "leg"
                )));
                assert!(has("route"));
                assert!(has(if event["phase"] == "past" {
                    "pastEvents"
                } else {
                    "nextEvents"
                }));
                assert!(has(if event["kind"] == "checkOut" {
                    "hotels"
                } else {
                    "flights"
                }));
            }
        }
    }

    #[test]
    fn templates_preserve_duration_but_not_travel_dates() {
        let mut v = sample();
        let route = ["saveTemplate", "route"];
        for (start, end, expected) in [
            ("2028-02-28", "2028-03-01", Some(2)),
            ("2028-03-01", "2028-03-02", Some(1)),
            ("2028-01-01", "2028-04-30", Some(120)),
            ("2028-01-01", "2028-05-01", None),
            ("2027-02-29", "2027-03-01", None),
            ("2027-03-01", "2027-02-28", None),
            ("2027-02-28", "2027-02-28", None),
            ("2027-02-28T00:00:00", "2027-03-01", None),
        ] {
            v["start_date"] = json!(start);
            v["end_date"] = json!(end);
            let result = read(&v, &route, "template");
            assert_eq!(result["nights"].as_i64(), expected);
            assert!(!result.to_string().contains(start));
            assert!(!result.to_string().contains(end));
            assert!(read(&v, &["repeatTrip", "hotels"], "template")
                .to_string()
                .find("nights")
                .is_none());
            assert_eq!(read(&v, &["repeatTrip", "route"], "template"), result);
        }
        v["start_date"] = json!("2028-03-01");
        v["end_date"] = json!("2028-03-02");
        v["origin_code"] = json!("TAS?secret");
        assert_eq!(read(&v, &route, "template"), json!({}));
    }

    #[test]
    fn room_meals_are_aggregate_only_even_when_reusable() {
        let mut row = sample();
        let mut b: Value = serde_json::from_str(row["snapshot_data"].as_str().unwrap()).unwrap();
        b["pricing"]["components"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "code":"meal_makkah_SECRET_room_4_dinner","label":"SECRET","amountUsd":40
            }));
        b["pricing"]["servicesSubtotalUsd"] = json!(940);
        row["snapshot_data"] = json!(b.to_string());
        let item = read(&row, ALL, "item");
        assert_eq!(item["extras"], json!(["visa", "meals", "esim"]));
        let meal = &item["breakdown"]
            .as_array()
            .unwrap()
            .iter()
            .find(|line| line["code"] == "extras")
            .unwrap();
        assert_eq!(meal["amountCents"], 4000);
        let template = read(
            &row,
            &["extras", "saveTemplate", "total", "breakdown"],
            "template",
        );
        assert_eq!(template, json!({"extras":["visa","meals","esim"]}));
        b["customization"]["meals"] = json!(false);
        b["pricing"]["components"][3]["code"] = json!("meal_makkah_SECRET_unsupported");
        row["snapshot_data"] = json!(b.to_string());
        assert!(read(&row, ALL, "item").get("breakdown").is_none());
        assert_eq!(
            read(&row, ALL, "template")["extras"],
            json!(["visa", "esim"])
        );
    }

    #[test]
    fn narrowing_access_cannot_recover_the_last_hidden_component_by_subtraction() {
        let row = sample();
        let components = ["flights", "hotels", "transfers"];
        for hidden in components {
            let mut revealed = BTreeSet::new();
            for mask in 0..8 {
                let mut rights = vec!["total", "breakdown"];
                for (i, k) in components.iter().enumerate() {
                    if *k != hidden && mask & (1 << i) != 0 {
                        rights.push(k);
                    }
                }
                let result = read(&row, &rights, "item");
                if let Some(lines) = result["breakdown"].as_array() {
                    for line in lines {
                        let k = field(line, "code");
                        assert!(rights.contains(&k) && k != hidden);
                        revealed.insert(k.to_owned());
                    }
                }
            }
            assert!(revealed.len() <= components.len() - 2);
        }
    }
}
