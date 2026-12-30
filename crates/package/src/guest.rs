//! Normalize a verified quote for storage without the notification envelope.
use super::{day, text};
use serde_json::{json, Value};
pub fn uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, v)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                v == b'-'
            } else {
                v.is_ascii_hexdigit()
            }
        })
}
pub fn proof(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|v| v.is_ascii_digit() || (b'a'..=b'f').contains(&v))
}
pub fn cents(v: &Value) -> Option<i64> {
    let n = v.as_f64()?;
    if !(0.01..=100_000_000.).contains(&n) {
        return None;
    }
    Some((n * 100.).round() as i64)
}
// The legacy projection looks up some contact fields recursively.
pub(crate) fn safe(v: &Value, depth: u8) -> bool {
    if depth > 12 {
        return false;
    }
    match v {
        Value::Array(a) => a.len() <= 128 && a.iter().all(|v| safe(v, depth + 1)),
        Value::Object(o) => {
            o.len() <= 80
                && o.iter().all(|(key, v)| {
                    let k = key.to_ascii_lowercase();
                    !k.contains("token")
                        && !k.contains("proof")
                        && !k.contains("password")
                        && !matches!(
                            k.as_str(),
                            "__proto__"
                                | "constructor"
                                | "prototype"
                                | "pilgrimid"
                                | "accountid"
                                | "bookingid"
                                | "pricing_snapshot_json"
                                | "email"
                                | "emailaddress"
                                | "phone"
                                | "phonenumber"
                                | "mobile"
                                | "displayname"
                                | "fullname"
                                | "notificationintent"
                                | "guestcheckout"
                                | "phoneverifiedat"
                                | "emailverifiedat"
                        )
                        && safe(v, depth + 1)
                })
        }
        Value::String(s) => s.len() <= 4096 && !s.contains('\0'),
        _ => true,
    }
}
pub fn payload(b: &Value, snap: &Value) -> Result<Value, &'static str> {
    let i = &b["input"];
    let r = &b["route"];
    let stay = &b["stay"];
    let c = &snap["bookingContract"];
    let plan = &c["stayPlan"];
    let who = &b["pilgrimProfile"];
    let names = |k: &str| text(who, k).trim();
    if ["firstName", "lastName"].iter().any(|k| {
        names(k).chars().count() < 2
            || names(k).chars().count() > 120
            || names(k).chars().any(char::is_control)
    }) {
        return Err("PILGRIM_NAME_INVALID");
    }
    let mut out = json!({"pilgrimProfile":{"firstName":names("firstName"),"lastName":names("lastName"),"telegram":"","whatsapp":""}});
    for k in [
        "planId",
        "input",
        "route",
        "stay",
        "stayPolicy",
        "selection",
        "customization",
        "includedServices",
        "hotelNames",
        "flight",
        "generatorTrace",
    ] {
        if !safe(&b[k], 0) {
            return Err("BOOKING_FIELD_INVALID");
        }
        out[k] = b[k].clone();
    }
    if !i["includeMadinah"].is_boolean()
        || !i["from"].is_string()
        || !b["flight"].is_string()
        || !b["hotelNames"]["makkah"].is_string()
        || !b["hotelNames"]["madinah"].is_string()
        || !b["includedServices"]
            .as_array()
            .is_some_and(|a| a.iter().all(Value::is_string))
        || !["adults", "rooms", "infants", "children"]
            .iter()
            .all(|k| i["travelers"][*k].as_u64().is_some_and(|v| v <= 9))
        || !["originCode", "outboundDestination", "returnOrigin"]
            .iter()
            .all(|k| text(r, k).len() == 3 && text(r, k).bytes().all(|v| v.is_ascii_uppercase()))
        || i["originCode"] != r["originCode"]
        || i["arrivalAirportCode"] != r["outboundDestination"]
    {
        return Err("BOOKING_FIELD_INVALID");
    }
    let start = day(text(i, "startDate")).ok_or("BOOKING_DATE_INVALID")?;
    let end = day(text(i, "endDate")).ok_or("BOOKING_DATE_INVALID")?;
    if start > end || (end - start).num_days() > 180 {
        return Err("BOOKING_DATE_INVALID");
    }
    let legs = c["legs"]
        .as_array()
        .ok_or("BOOKING_QUOTE_REFRESH_REQUIRED")?;
    if legs.is_empty()
        || legs.len() > 2
        || legs[0]["departureDate"] != i["startDate"]
        || (legs.len() == 2 && legs[1]["departureDate"] != i["endDate"])
    {
        return Err("BOOKING_QUOTE_DATE_MISMATCH");
    }
    if !plan.is_object() || c["stayPolicy"] != b["stayPolicy"] {
        return Err("BOOKING_QUOTE_REFRESH_REQUIRED");
    }
    for k in [
        "totalNights",
        "totalDays",
        "makkahNights",
        "makkahCheckIn",
        "makkahCheckOut",
        "madinahCheckIn",
        "madinahCheckOut",
        "madinahNights",
    ] {
        if k == "madinahNights" && stay[k].is_null() && plan[k] == 0 {
            continue;
        }
        if stay[k] != plan[k] {
            return Err("BOOKING_QUOTE_STAY_MISMATCH");
        }
    }
    for (city, sel, room) in [
        ("makkahHotel", "makkahHotelId", "makkahRoomId"),
        ("madinahHotel", "madinahHotelId", "madinahRoomId"),
    ] {
        let trace = &b["generatorTrace"][city];
        if trace["hotelId"] != b["selection"][sel]
            || (!c[room].is_null() && b["selection"][room] != c[room])
        {
            return Err("BOOKING_QUOTE_ROOM_MISMATCH");
        }
    }
    // Match selected rooms to the signed supplier result. Do not expose internal prebook IDs or costs.
    let chosen = &b["generatorTrace"]["nuiteeRooms"];
    let sealed = &snap["nuiteeRooms"];
    if !chosen.is_null() || !sealed.is_null() {
        let requested = chosen.as_array().ok_or("BOOKING_QUOTE_ROOM_MISMATCH")?;
        let verified = sealed.as_array().map(Vec::as_slice).unwrap_or(&[]);
        if requested.len() != verified.len() {
            return Err("BOOKING_QUOTE_ROOM_MISMATCH");
        }
        let mut used = std::collections::BTreeSet::new();
        let mut rooms = Vec::new();
        for item in requested {
            let id = text(item, "id");
            let Some(room) = verified.iter().find(|r| text(r, "id") == id) else {
                return Err("BOOKING_QUOTE_ROOM_MISMATCH");
            };
            if id.is_empty() || !used.insert(id) {
                return Err("BOOKING_QUOTE_ROOM_MISMATCH");
            }
            let mut public = json!({});
            for k in [
                "id", "city", "hotelId", "offerId", "roomId", "checkin", "checkout", "adults",
                "children",
            ] {
                if item[k] != room[k] {
                    return Err("BOOKING_QUOTE_ROOM_MISMATCH");
                }
                public[k] = room[k].clone();
            }
            public["meals"] = room["meals"].clone();
            if let Some(bundle) = item.get("mealBundleRequested") {
                public["mealBundleRequested"] = bundle.clone();
            }
            rooms.push(public);
        }
        out["generatorTrace"]["nuiteeRooms"] = json!(rooms);
    }
    for (k, src) in [
        ("totalUsd", "publicTotalUsd"),
        ("perPilgrimUsd", "publicPricePerPilgrimUsd"),
    ] {
        let price = &snap["totals"][src];
        cents(price).ok_or("BOOKING_PRICE_INVALID")?;
        out[k] = price.clone();
    }
    // Use only the public breakdown embedded in the server-sealed quote.
    // Never trust a tripSummary in the incoming booking.
    if snap["tripSummary"]["version"] == "trip-summary-v2" {
        out["tripSummary"] = snap["tripSummary"].clone();
    }
    // Swift dictionaries can change order across retries.
    out.sort_all_objects();
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_swift_request_ids() {
        assert!(uuid("4b2ef00d-31c6-47c1-b56a-c7cabe3389b7"));
        assert!(!uuid("4b2ef00d-31c6-47c1-b56a-c7cabe3389b"));
        assert!(!proof(&"G".repeat(64)));
        assert!(proof(&"f".repeat(64)));
    }
    #[test]
    fn checks_amounts_and_nested_overrides() {
        assert_eq!(cents(&json!(100.18)), Some(10018));
        assert_eq!(cents(&json!(-0.1)), None);
        assert_eq!(cents(&json!("1")), None);
        assert!(!safe(&json!({"customization":[{"accessToken":"a"}]}), 0));
        assert!(!safe(
            &json!({"outbound":{"email":"other@example.invalid"}}),
            0
        ));
    }
}
