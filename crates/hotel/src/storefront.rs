//! Public iOS snapshot schema. The package itself is server-owned. The only
//! user-supplied fields eligible for a derived snapshot are booking preferences.
pub mod generate;
use crate::nuitee::text;
use chrono::{DateTime, NaiveDate};
use serde_json::{json, Value};

pub fn package_id(id: &str) -> bool {
    id.len() == 10 && id.bytes().all(|b| b.is_ascii_digit())
}
pub fn mode(value: &str) -> bool {
    matches!(value, "hotel-first" | "flight-first")
}
fn day(s: &str) -> bool {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok_and(|d| d.to_string() == s)
}
fn code(v: &str) -> bool {
    v.len() == 3 && v.bytes().all(|b| b.is_ascii_uppercase())
}
fn fields(v: &Value, keys: &[&str]) -> Option<Value> {
    let mut out = json!({});
    for &k in keys {
        out[k] = json!(v[k].as_str()?);
    }
    Some(out)
}
fn leg(v: &Value) -> Option<Value> {
    if !code(text(v, "origin")) || !code(text(v, "destination")) || v["origin"] == v["destination"]
    {
        return None;
    }
    let mut out = fields(
        v,
        &[
            "airline",
            "airlineCode",
            "flightNumber",
            "origin",
            "destination",
            "departureAt",
            "arrivalAt",
            "cabinClass",
        ],
    )?;
    out["durationMinutes"] = json!(v["durationMinutes"].as_u64().filter(|&n| n <= 10080)?);
    out["stops"] = json!(v["stops"].as_u64().filter(|&n| n <= 32)?);
    Some(out)
}

pub fn config(v: &Value) -> Option<Value> {
    let mut out = json!({});
    for k in [
        "adults",
        "children",
        "infants",
        "rooms",
        "haramainTicketCount",
    ] {
        out[k] = json!(v[k].as_u64().filter(|&n| n <= 9)?);
    }
    let n = |k: &str| v[k].as_u64().unwrap_or(0);
    let pax = n("adults") + n("children");
    if n("adults") == 0
        || pax + n("infants") > 9
        || n("rooms") == 0
        || n("rooms") > pax
        || n("adults") > 5 * n("rooms")
        || n("haramainTicketCount") > pax
    {
        return None;
    }
    for k in [
        "makkahLunch",
        "makkahDinner",
        "madinahDinner",
        "haramainEnabled",
    ] {
        out[k] = json!(v[k].as_bool()?)
    }
    for k in ["makkahRoomId", "madinahRoomId", "transferVehicle"] {
        if !v[k].is_null() {
            out[k] = json!(v[k].as_str().filter(|s| crate::valid_id(s))?)
        }
    }
    if !matches!(
        text(&out, "transferVehicle"),
        "" | "malibu" | "carnival" | "yukon"
    ) {
        return None;
    }
    let class = v["haramainFareClass"].as_str()?;
    if !matches!(class, "economy" | "business" | "standard") {
        return None;
    }
    out["haramainFareClass"] = json!(class);
    Some(out)
}

pub fn snapshot(v: &Value, now: i64) -> Option<Value> {
    if !package_id(text(v, "id"))
        || !mode(text(v, "entryMode"))
        || !text(v, "status").eq_ignore_ascii_case("ready")
        || !matches!(
            text(v, "tier"),
            "economy" | "standard" | "comfort" | "luxury"
        )
        || !matches!(text(v, "kind"), "makkah-only" | "makkah-madinah")
        || v["currency"] != "USD"
    {
        return None;
    }
    let start = text(v, "startDate");
    let end = text(v, "endDate");
    if !day(start)
        || !day(end)
        || start >= end
        || start
            < DateTime::from_timestamp_millis(now)?
                .date_naive()
                .to_string()
                .as_str()
    {
        return None;
    }
    let outbound = leg(&v["outbound"])?;
    let inbound = leg(&v["inbound"])?;
    if outbound["origin"] != v["originCode"]
        || outbound["destination"] != v["destinationCode"]
        || (inbound["destination"] != v["originCode"]
            && !(inbound["destination"] == "TAS"
                && generate::origin_city(text(v, "originCode")).is_some()))
        || !text(&outbound, "departureAt").starts_with(start)
        || !text(&inbound, "departureAt").starts_with(end)
        || DateTime::parse_from_rfc3339(text(&outbound, "departureAt"))
            .is_ok_and(|d| d.timestamp_millis() <= now)
    {
        return None;
    }
    let mut out = fields(
        v,
        &[
            "id",
            "entryMode",
            "status",
            "originCode",
            "originCity",
            "destinationCode",
            "tier",
            "kind",
            "startDate",
            "endDate",
            "providerItineraryId",
            "outboundOfferId",
            "inboundOfferId",
            "imageUrl",
            "hotelName",
            "routeSummary",
            "currency",
        ],
    )?;
    for k in ["outboundOfferId", "inboundOfferId"] {
        if !crate::valid_id(text(v, k)) {
            return None;
        }
    }
    out["outbound"] = outbound;
    out["inbound"] = inbound;
    for k in ["totalDays", "totalNights"] {
        out[k] = json!(v[k].as_u64().filter(|n| (1..=91).contains(n))?)
    }
    for k in ["pricePerPerson", "totalPackagePrice"] {
        out[k] = json!(v[k].as_f64().filter(|n| n.is_finite() && *n > 0.)?)
    }
    for k in [
        "makkahNights",
        "madinahNights",
        "hotelFirstVariantIndex",
        "hotelFirstVariantMinDays",
        "hotelFirstVariantMaxDays",
        "hotelFirstEngineVersion",
        "hotelStars",
        "hotelReviewCount",
    ] {
        if let Some(n) = v[k].as_u64() {
            out[k] = json!(n)
        }
    }
    for k in [
        "hotelFirstVariant",
        "hotelFirstAnchorCity",
        "hotelFirstAnchorHotelId",
        "hotelSecondaryName",
        "hotelCity",
        "makkahHotelId",
        "madinahHotelId",
    ] {
        if let Some(s) = v[k].as_str() {
            out[k] = json!(s)
        }
    }
    out["isEstimated"] = json!(v["isEstimated"].as_bool()?);
    out["hotelRating"] = json!(v["hotelRating"].as_f64());
    out["hotelImages"] = json!(v["hotelImages"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .take(24)
        .collect::<Vec<_>>());
    if !v["configuration"].is_null() {
        out["configuration"] = config(&v["configuration"])?
    }
    Some(out)
}
pub fn matches_parent(base: &Value, proposal: &Value) -> bool {
    [
        "entryMode",
        "tier",
        "kind",
        "originCode",
        "destinationCode",
        "startDate",
        "endDate",
        "outboundOfferId",
        "inboundOfferId",
        "makkahHotelId",
        "madinahHotelId",
    ]
    .iter()
    .all(|&k| base[k] == proposal[k])
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Value {
        let leg = json!({"origin":"TAS","destination":"JED","airline":"Example","airlineCode":"XX","flightNumber":"XX1","departureAt":"2027-03-01T10:00:00Z","arrivalAt":"2027-03-01T14:00:00Z","durationMinutes":240,"stops":0,"cabinClass":"economy","netFare":13});
        let mut back = leg.clone();
        back["origin"] = json!("JED");
        back["destination"] = json!("TAS");
        back["departureAt"] = json!("2027-03-05T10:00:00Z");
        back["arrivalAt"] = json!("2027-03-05T14:00:00Z");
        json!({"id":"1234567890","entryMode":"hotel-first","status":"ready","originCode":"TAS","originCity":"Tashkent","destinationCode":"JED","tier":"standard","kind":"makkah-only","startDate":"2027-03-01","endDate":"2027-03-05","totalNights":4,"totalDays":5,"outbound":leg,"inbound":back,"providerItineraryId":"curated:a+b","outboundOfferId":"a","inboundOfferId":"b","imageUrl":"https://example.org/h","hotelImages":[],"hotelName":"Example","makkahHotelId":"hotel","routeSummary":"TAS JED","pricePerPerson":500,"totalPackagePrice":1000,"currency":"USD","isEstimated":true,"staffNotes":"private"})
    }
    #[test]
    fn publication_requires_exact_scope_and_fresh_positive_offer() {
        let mut p = sample();
        let safe = snapshot(&p, 0).unwrap();
        assert!(safe.get("staffNotes").is_none());
        assert!(safe["outbound"].get("netFare").is_none());
        assert!(snapshot(&p, 2_000_000_000_000).is_none());
        p["pricePerPerson"] = json!(0);
        assert!(snapshot(&p, 0).is_none());
        p["pricePerPerson"] = json!(500);
        p["status"] = json!("draft");
        assert!(snapshot(&p, 0).is_none());
        assert!(!package_id("12345-7890"));
    }
    #[test]
    fn proposal_cannot_switch_flight_and_configuration_excludes_client_totals() {
        let p = sample();
        let mut v = p.clone();
        v["outboundOfferId"] = json!("another");
        assert!(!matches_parent(&p, &v));
        let mut c = json!({"adults":2,"children":0,"infants":0,"rooms":1,"haramainTicketCount":0,"haramainEnabled":false,"haramainFareClass":"economy","makkahLunch":false,"makkahDinner":false,"madinahDinner":false,"totalPackagePrice":1});
        assert!(config(&c).unwrap().get("totalPackagePrice").is_none());
        c["rooms"] = json!(0);
        assert!(config(&c).is_none());
    }
}
