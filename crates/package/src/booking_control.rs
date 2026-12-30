//! Booking edits and financial-history safeguards, independent of Worker runtime.
use serde_json::{json, Map, Value};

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
// Historical entries are read only. An unconfirmed booking cannot be
// erased after a settlement, a refund or a previously granted adjustment.
pub const FINANCIAL_TABLES: &[&str] = &[
    "booking_payment_receipts",
    "booking_receipt_reviews_v3",
    "booking_payment_reconciliation_v3",
    "booking_cancellation_v3",
    "booking_refunds_v3",
    "booking_financial_close_v3",
    "iumrah_friends_redemptions",
    "iumrah_friends_credit_ledger",
];
pub fn preserve_financial_table(name: &str) -> bool {
    FINANCIAL_TABLES
        .iter()
        .any(|t| t.eq_ignore_ascii_case(name))
        || name.to_ascii_lowercase().ends_with("_ledger")
}
pub fn has_paid_history(row: &Value) -> bool {
    ["old_status", "new_status"]
        .iter()
        .filter_map(|k| row[*k].as_str())
        .any(|v| {
            paid_source(v)
                || matches!(
                    v.trim().to_ascii_lowercase().as_str(),
                    "refund" | "refunded" | "chargeback"
                )
        })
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
    fn paid_state_requires_both_sources() {
        assert!(!is_paid("PAID", "payment_pending", "paid"));
        assert!(!is_paid("COMPLETED", "completed", "refunded"));
        assert!(is_paid("DOCUMENTS_READY", "booking_confirmed", "paid"));
    }
    #[test]
    fn past_payment_blocks_unconfirmed_erase_even_after_status_reset() {
        assert!(has_paid_history(
            &json!({"old_status":"booking_confirmed","new_status":"availability_check"})
        ));
        assert!(has_paid_history(&json!({"new_status":"refunded"})));
        assert!(!has_paid_history(
            &json!({"old_status":"new","new_status":"availability_check"})
        ));
        for table in FINANCIAL_TABLES {
            assert!(preserve_financial_table(table))
        }
        assert!(preserve_financial_table("additional_LEDGER"));
        assert!(!preserve_financial_table("booking_documents"));
    }
    #[test]
    fn edits_preserve_already_recorded_payable_amounts() {
        let mut p =
            json!({"totalUsd":1100,"iumrahFriends":{"payableUsd":1000,"totalDiscountUsd":100}});
        let old = p["iumrahFriends"].clone();
        let edits = json!({"totalUsd":1,"iumrahFriends":{"payableUsd":0}});
        contact(&mut p, &edits);
        customization(&mut p, &edits);
        assert_eq!(p["totalUsd"], 1100);
        assert_eq!(p["iumrahFriends"], old);
    }
}
