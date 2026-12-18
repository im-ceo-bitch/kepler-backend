//! Booking edits and Friends policy, independent of Worker runtime.
use serde_json::{json, Map, Value};
use unicode_normalization::UnicodeNormalization;

pub fn clean(v: &Value, max: usize) -> String {
    v.as_str().unwrap_or("").trim().chars().take(max).collect()
}
fn object(v: &Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}
pub fn contact(payload: &mut Value, body: &Value) {
    let mut profile = object(&payload["pilgrimProfile"]);
    profile.insert("telegram".into(), json!(clean(&body["telegram"], 180)));
    profile.insert("whatsapp".into(), json!(clean(&body["whatsapp"], 100)));
    payload["pilgrimProfile"] = json!(profile);
}
pub fn customization(payload: &mut Value, body: &Value) -> Value {
    let mut current = object(&payload["customization"]);
    let mut services = Vec::new();
    if let Some(items) = payload["includedServices"].as_array() {
        for v in items.iter().filter_map(Value::as_str) {
            if !matches!(v, "ziyaratMakkah" | "ziyaratMadinah" | "esim")
                && !services.iter().any(|s: &String| s == v)
            {
                services.push(v.to_owned());
            }
        }
    }
    for key in ["ziyaratMakkah", "ziyaratMadinah", "esim"] {
        let enabled = (key != "ziyaratMadinah" || payload["input"]["includeMadinah"] == true)
            && body[key]
                .as_bool()
                .unwrap_or_else(|| current.get(key) != Some(&Value::Bool(false)));
        current.insert(key.into(), json!(enabled));
        if enabled {
            services.push(key.into());
        }
    }
    payload["includedServices"] = json!(services);
    payload["customization"] = json!(current);
    payload["customization"].clone()
}
pub fn role(body: &Value) -> &'static str {
    if matches!(
        clean(&body["role"], 32).to_lowercase().as_str(),
        "madinah" | "medina"
    ) {
        "madinah"
    } else {
        "makkah"
    }
}
pub fn category(body: &Value) -> Option<String> {
    let c = clean(&body["roomCategory"], 32).to_ascii_uppercase();
    matches!(c.as_str(), "DOUBLE" | "TRIPLE" | "QUADRUPLE").then_some(c)
}
pub fn city_matches(role: &str, city: &str) -> bool {
    let city = city.trim().to_lowercase();
    city.is_empty()
        || if role == "madinah" {
            matches!(city.as_str(), "madinah" | "medina" | "al madinah")
        } else {
            matches!(city.as_str(), "makkah" | "mecca")
        }
}
fn optional_text(v: &Value, max: usize) -> Value {
    let s = clean(v, max);
    if s.is_empty() {
        Value::Null
    } else {
        json!(s)
    }
}
pub fn hotel_update(
    payload: &mut Value,
    body: &Value,
    hotel: &Value,
    category_row: Option<&Value>,
) -> Value {
    let role = role(body);
    let cat = category(body);
    let room_id = optional_text(&body["roomId"], 180);
    let mut source = optional_text(&body["roomSource"], 80);
    if source.is_null() {
        source = if cat.is_some() {
            json!("iumrahPrimary")
        } else if !room_id.is_null() {
            json!("hotelInventory")
        } else {
            Value::Null
        };
    }
    let mut names = object(&payload["hotelNames"]);
    names.insert(role.into(), hotel["name"].clone());
    payload["hotelNames"] = json!(names);
    let mut selection = object(&payload["selection"]);
    selection.insert(format!("{role}HotelId"), hotel["id"].clone());
    selection.insert(format!("{role}RoomId"), room_id.clone());
    selection.insert(format!("{role}RoomCategory"), json!(cat));
    payload["selection"] = json!(selection);
    let room_name = category_row
        .map(|v| v["display_name"].clone())
        .unwrap_or_else(|| optional_text(&body["roomName"], 220));
    let room_beds = category_row
        .map(|v| v["bed_configuration"].clone())
        .unwrap_or_else(|| optional_text(&body["roomBeds"], 220));
    let guests = category_row
        .map(|v| v["max_guests"].clone())
        .unwrap_or_else(|| json!(body["roomMaxGuests"].as_f64().map(|n| n.round().max(1.))));
    let snapshot = json!({"hotelId":hotel["id"],"hotelName":hotel["name"],"city":hotel["city"].as_str().filter(|v|!v.is_empty()).unwrap_or(if role=="madinah"{"Madinah"}else{"Makkah"}),"coverImageURL":optional_text(&body["coverImageURL"],700),"roomId":room_id,"roomName":room_name,"roomBeds":room_beds,"roomSizeM2":body["roomSizeM2"].as_f64(),"roomMaxGuests":guests,"roomCategory":cat,"roomSource":source});
    payload[if role == "madinah" {
        "madinahHotelSelection"
    } else {
        "hotelSelection"
    }] = snapshot.clone();
    snapshot
}
pub fn gift_code(v: &Value) -> Option<String> {
    let code: String = clean(v, 40)
        .nfkc()
        .flat_map(char::to_uppercase)
        .filter(|c| !c.is_whitespace())
        .collect();
    let bytes = code.as_bytes();
    (bytes.len() == 14
        && (bytes.starts_with(b"IUMF-") || bytes.starts_with(b"IUMG-"))
        && bytes[5..]
            .iter()
            .all(|c| c.is_ascii_uppercase() || matches!(c, b'2'..=b'9')))
    .then_some(code)
}
pub fn max_discount(total: f64) -> f64 {
    total.max(0.).min(if total > 2000. { 200. } else { 100. })
}
pub fn paid_source(s: &str) -> bool {
    matches!(
        s.trim().replace('-', "_").to_uppercase().as_str(),
        "PAID"
            | "BOOKING_CONFIRMED"
            | "DOCUMENTS_READY"
            | "READY_TO_TRAVEL"
            | "IN_TRIP"
            | "COMPLETED"
    )
}
pub fn refunded(s: &str) -> bool {
    matches!(
        s.trim().to_lowercase().as_str(),
        "refunded" | "refund" | "chargeback" | "cancelled" | "canceled"
    )
}
pub fn is_paid(source: &str, mirror: &str, payment: &str) -> bool {
    paid_source(source)
        && matches!(
            mirror.to_lowercase().as_str(),
            "booking_confirmed" | "ready_to_travel" | "in_trip" | "completed"
        )
        && !refunded(payment)
        && !matches!(payment.trim().to_lowercase().as_str(), "unpaid" | "failed")
}
pub fn summary(
    id: &str,
    total: f64,
    confirmed: bool,
    credits: f64,
    balance: f64,
    gifts: &[Value],
) -> Value {
    let gift: f64 = gifts
        .iter()
        .filter_map(|v| v["discount_usd"].as_f64())
        .sum();
    let discount = gift + credits;
    json!({"ok":true,"bookingID":id,"identityConfirmed":confirmed,"totalUsd":total,"maxDiscountUsd":max_discount(total),"giftDiscountUsd":gift,"creditAppliedUsd":credits,"totalDiscountUsd":discount,"remainingAllowanceUsd":(max_discount(total)-discount).max(0.),"payableUsd":(total-discount).max(0.),"availableCreditUsd":balance.max(0.),"appliedGifts":gifts.iter().map(|g|json!({"code":g["gift_token"],"discountUsd":g["discount_usd"],"rewardStatus":g["reward_status"]})).collect::<Vec<_>>()})
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn contact_preserves_verified_identity() {
        let mut p = json!({"pilgrimProfile":{"email":"a@example.org","phoneVerifiedAt":"stamp"},"totalUsd":500});
        contact(
            &mut p,
            &json!({"telegram":"  @a ","whatsapp":12,"email":"evil"}),
        );
        assert_eq!(
            p,
            json!({"pilgrimProfile":{"email":"a@example.org","phoneVerifiedAt":"stamp","telegram":"@a","whatsapp":""},"totalUsd":500})
        );
    }
    #[test]
    fn customization_preserves_other_services() {
        let mut p = json!({"customization":{"extra":4},"input":{"includeMadinah":false},"includedServices":["visa","visa","esim",1,"ziyaratMadinah"]});
        assert_eq!(
            customization(&mut p, &json!({"ziyaratMadinah":true,"esim":false})),
            json!({"extra":4,"ziyaratMakkah":true,"ziyaratMadinah":false,"esim":false})
        );
        assert_eq!(p["includedServices"], json!(["visa", "ziyaratMakkah"]));
    }
    #[test]
    fn hotel_uses_canonical_category() {
        let mut p = json!({"selection":{"flightId":"F"},"hotelNames":{"makkah":"Old"}});
        let s = hotel_update(
            &mut p,
            &json!({"role":"medina","roomCategory":" triple ","roomName":"fake"}),
            &json!({"id":"H","name":"Hotel","city":"Madinah"}),
            Some(&json!({"display_name":"Triple","bed_configuration":"3 beds","max_guests":3})),
        );
        assert_eq!(s["roomName"], "Triple");
        assert_eq!(p["hotelNames"]["makkah"], "Old");
        assert_eq!(p["selection"]["flightId"], "F");
        assert_eq!(p["selection"]["madinahRoomCategory"], "TRIPLE");
        assert!(!city_matches("madinah", "Makkah"));
    }
    #[test]
    fn gifts_normalize() {
        assert_eq!(
            gift_code(&json!(" ｉｕｍｆ-ABC 234XYZ ")).as_deref(),
            Some("IUMF-ABC234XYZ")
        );
        assert!(gift_code(&json!("IUMF-ABC234XY1")).is_none());
    }
    #[test]
    fn reward_boundaries() {
        assert_eq!(max_discount(49.0), 49.);
        assert_eq!(max_discount(2000.), 100.);
        assert_eq!(max_discount(2000.01), 200.);
        assert!(!is_paid("PAID", "payment_pending", "paid"));
        assert!(!is_paid("COMPLETED", "completed", "refunded"));
        assert!(is_paid("DOCUMENTS_READY", "booking_confirmed", "paid"));
    }
    #[test]
    fn summary_calculation() {
        let s = summary(
            "A",
            2100.,
            true,
            100.,
            200.,
            &[json!({"gift_token":"X","discount_usd":100,"reward_status":"pending"})],
        );
        assert_eq!(s["remainingAllowanceUsd"], 0.);
        assert_eq!(s["payableUsd"], 1900.);
    }
}
