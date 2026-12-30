//! iOS trip checkout contract. No client-supplied price, ownership or review state.
pub mod settlement;
use chrono::NaiveDate;
use serde_json::{json, Value};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Action<'a> {
    Booking,
    Sync,
    Checkout,
    Itinerary,
    Feedback,
    Refund,
    Cancel,
    Traveler(u64),
    Passport(u64),
    Receipt,
    ReceiptFile(&'a str),
    Document(&'a str),
    Qr,
}

impl Action<'_> {
    pub fn method(self) -> &'static str {
        match self {
            Self::Sync | Self::Feedback | Self::Cancel | Self::Passport(_) | Self::Receipt => {
                "POST"
            }
            Self::Traveler(_) => "PUT",
            _ => "GET",
        }
    }
    pub fn account_only(self) -> bool {
        matches!(
            self,
            Self::Traveler(_)
                | Self::Passport(_)
                | Self::Receipt
                | Self::ReceiptFile(_)
                | Self::Document(_)
                | Self::Qr
        )
    }
}

fn opaque_id(id: &str) -> bool {
    (1..=160).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}
fn position(v: &str) -> Option<u64> {
    if v.starts_with('0') || !v.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    v.parse().ok().filter(|p| (1..=100).contains(p))
}
pub fn route(path: &str) -> Option<(&str, Action<'_>)> {
    use Action::*;
    let result = if let Some(id) = path.strip_prefix("/api/bookings/") {
        (id, Booking)
    } else if let Some(rest) = path.strip_prefix("/api/catalog/hotels/client/bookings/") {
        let (id, op) = rest.split_once('/')?;
        (
            id,
            match op {
                "cancel-request" => Cancel,
                "refund-preview" => Refund,
                _ => return None,
            },
        )
    } else {
        let rest = path.strip_prefix("/api/catalog/hotels/client/trips/")?;
        let (id, tail) = rest.split_once('/')?;
        let op = match tail.split('/').collect::<Vec<_>>().as_slice() {
            ["sync"] => Sync,
            ["checkout"] => Checkout,
            ["itinerary"] => Itinerary,
            ["feedback"] => Feedback,
            ["travelers", pos] => Traveler(position(pos)?),
            ["travelers", pos, "passport"] => Passport(position(pos)?),
            ["receipt"] => Receipt,
            ["payme-qr"] | ["media", "payment-qr"] => Qr,
            ["media", media] => {
                if let Some(k) = media.strip_prefix("receipt-").filter(|v| opaque_id(v)) {
                    ReceiptFile(k)
                } else if let Some(k) = media.strip_prefix("document-").filter(|v| opaque_id(v)) {
                    Document(k)
                } else {
                    return None;
                }
            }
            ["receipts", key] if opaque_id(key) => ReceiptFile(key),
            ["documents", key] if opaque_id(key) => Document(key),
            _ => return None,
        };
        (id, op)
    };
    let b = result.0.as_bytes();
    (b.len() == 16
        && b.starts_with(b"IUM-")
        && b[4..8].iter().all(u8::is_ascii_digit)
        && b[8] == b'-'
        && b[9..]
            .iter()
            .all(|c| c.is_ascii_uppercase() || matches!(*c, b'2'..=b'9')))
    .then_some(result)
}

/// Authorization is bound to the booking, the stored key prefix and the kind of media.
/// Never follow URLs or return an arbitrary R2 key supplied by a client.
pub fn allowed_media_key(action: Action<'_>, id: &str, key: &str) -> bool {
    let prefix = match action {
        Action::Document(_) => "travel-documents",
        Action::ReceiptFile(_) => "receipts",
        Action::Qr => "payment-qr",
        _ => return false,
    };
    let path = key.strip_prefix("private/").unwrap_or(key);
    let mut parts = path.split('/');
    if parts.next() != Some(prefix) || parts.next() != Some(id) {
        return false;
    }
    let Some(file) = parts.next() else {
        return false;
    };
    parts.next().is_none()
        && !file.is_empty()
        && file.len() <= 255
        && !file.starts_with('.')
        && !file.contains("..")
        && file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

pub const FORM_KEYS: [&str; 18] = [
    "relationship",
    "firstName",
    "middleName",
    "lastName",
    "gender",
    "dateOfBirth",
    "placeOfBirth",
    "nationality",
    "residenceCountry",
    "passportNumber",
    "passportIssueDate",
    "passportExpiryDate",
    "passportIssuingCountry",
    "phone",
    "email",
    "emergencyName",
    "emergencyPhone",
    "emergencyRelation",
];
fn day(v: &str) -> Option<NaiveDate> {
    if v.len() != 10 {
        return None;
    }
    NaiveDate::parse_from_str(v, "%Y-%m-%d").ok()
}

/// The iOS editor submits text before it uploads the passport photo. Completion
/// is set in the database only once both operations have succeeded.
pub fn form(input: &Value, today: &str) -> Option<Value> {
    let mut v = json!({});
    for field in FORM_KEYS {
        let item = match input.get(field) {
            None => "",
            Some(x) => x.as_str()?.trim(),
        };
        if item.chars().count() > 254 || item.chars().any(char::is_control) {
            return None;
        }
        v[field] = json!(item);
    }
    for key in [
        "firstName",
        "lastName",
        "nationality",
        "passportNumber",
        "phone",
        "emergencyName",
        "emergencyPhone",
    ] {
        if v[key] == "" {
            return None;
        }
    }
    if !matches!(
        v["relationship"].as_str()?,
        "self"
            | "spouse"
            | "mother"
            | "father"
            | "brother"
            | "sister"
            | "child"
            | "relative"
            | "friend"
            | "other"
    ) || !matches!(v["gender"].as_str()?, "male" | "female")
    {
        return None;
    }
    let now = day(today)?;
    let birth = day(v["dateOfBirth"].as_str()?)?;
    let expiry = day(v["passportExpiryDate"].as_str()?)?;
    if birth > now || expiry <= now {
        return None;
    }
    if v["passportIssueDate"] != "" {
        let issued = day(v["passportIssueDate"].as_str()?)?;
        if issued < birth || issued > now {
            return None;
        }
    }
    Some(v)
}

/// Trust only the stored booking composition. Handle pre-composition records
/// using their canonical count, never a client-supplied position or type.
pub fn composition(payload: &Value, count: u64) -> Option<Vec<&'static str>> {
    if !(1..=100).contains(&count) {
        return None;
    }
    let people = &payload["input"]["travelers"];
    if people.is_null() {
        return Some(vec!["adult"; count as usize]);
    }
    let mut types = Vec::new();
    for (key, kind) in [
        ("adults", "adult"),
        ("children", "child"),
        ("infants", "infant"),
    ] {
        let n = match people.get(key) {
            None => 0,
            Some(v) => v.as_u64()?,
        };
        if n > count || (key == "adults" && n == 0) {
            return None;
        }
        types.extend(std::iter::repeat_n(kind, n as usize));
    }
    (types.len() == count as usize).then_some(types)
}

pub fn traveler(row: &Value, position: u64, kind: &str) -> Value {
    let mut result = json!({"position":position,"travelerType":kind,"hasPassport":row["hasPassport"]==1,"completed":row["completed"]==1});
    for key in FORM_KEYS {
        result[key] = json!(row[key].as_str().unwrap_or(""));
    }
    if result["relationship"] == "" {
        result["relationship"] = json!(if position == 1 { "self" } else { "other" });
    }
    result
}

pub fn image_extension(mime: &str, bytes: &[u8]) -> Option<&'static str> {
    match mime {
        "image/jpeg"
            if bytes.len() > 4
                && bytes.starts_with(&[0xff, 0xd8, 0xff])
                && bytes.ends_with(&[0xff, 0xd9]) =>
        {
            Some("jpg")
        }
        "image/png"
            if bytes.starts_with(b"\x89PNG\r\n\x1a\n")
                && bytes.get(12..16) == Some(b"IHDR")
                && bytes.ends_with(b"IEND\xaeB\x60\x82") =>
        {
            Some("png")
        }
        "image/webp"
            if bytes.starts_with(b"RIFF")
                && bytes.get(8..12) == Some(b"WEBP")
                && bytes.len() > 16 =>
        {
            Some("webp")
        }
        "image/heic" | "image/heif"
            if bytes.len() >= 24
                && bytes.get(4..8) == Some(b"ftyp")
                && matches!(
                    bytes.get(8..12),
                    Some(b"heic" | b"heix" | b"mif1" | b"msf1")
                ) =>
        {
            Some("heic")
        }
        _ => None,
    }
}

/// Project only RemoteBooking fields. Old storage may also contain verification
/// proofs, internal pricing, notification intents or authentication metadata.
pub fn public_booking(mut data: Value) -> Value {
    if let Some(obj) = data.as_object_mut() {
        obj.retain(|k, _| {
            matches!(
                k.as_str(),
                "id" | "status"
                    | "planId"
                    | "totalUsd"
                    | "perPilgrimUsd"
                    | "input"
                    | "route"
                    | "stay"
                    | "hotelNames"
                    | "flight"
                    | "createdAt"
                    | "updatedAt"
                    | "pilgrimProfile"
                    | "hotelSelection"
                    | "madinahHotelSelection"
                    | "customization"
                    | "includedServices"
                    | "generatorTrace"
                    | "offerPackageID"
            )
        });
        if let Some(profile) = obj.get_mut("pilgrimProfile").and_then(Value::as_object_mut) {
            profile.retain(|k, _| {
                matches!(
                    k.as_str(),
                    "firstName" | "lastName" | "telegram" | "whatsapp"
                )
            });
            for field in ["firstName", "lastName", "telegram", "whatsapp"] {
                if !profile.get(field).is_some_and(Value::is_string) {
                    profile.insert(field.into(), json!(""));
                }
            }
        }
    }
    data
}

pub fn merge_profile(booking: &mut Value, body: &Value) -> bool {
    if !body.is_object() || !booking.is_object() {
        return false;
    }
    for field in [
        "firstName",
        "lastName",
        "displayName",
        "telegram",
        "whatsapp",
    ] {
        if let Some(v) = body.get(field) {
            let Some(text) = v.as_str().map(str::trim) else {
                return false;
            };
            if text.chars().count() > 180 || text.chars().any(char::is_control) {
                return false;
            }
            if text.is_empty() {
                continue;
            }
            if booking["pilgrimProfile"].is_null() {
                booking["pilgrimProfile"] = json!({});
            }
            if !booking["pilgrimProfile"].is_object() {
                return false;
            }
            booking["pilgrimProfile"][field] = json!(text);
        }
    }
    if booking["generatorTrace"].is_null() && body["generatorTrace"].is_object() {
        if !super::guest::safe(&body["generatorTrace"], 0) {
            return false;
        }
        booking["generatorTrace"] = body["generatorTrace"].clone();
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_checkout_routes_and_ownership() {
        let base = "/api/catalog/hotels/client/trips/IUM-2026-ABCD234/";
        for suffix in [
            "travelers/1",
            "travelers/2/passport",
            "receipt",
            "receipts/rcp-123",
            "documents/ref_2",
            "payme-qr",
            "media/payment-qr",
            "media/receipt-rcp-123",
            "media/document-ref_2",
        ] {
            assert!(route(&format!("{base}{suffix}")).unwrap().1.account_only());
        }
        for suffix in [
            "travelers/0",
            "travelers/+1",
            "travelers/01",
            "receipt/file",
            "receipts/../x",
            "documents/%2F",
            "media/receipt-",
            "media/receipt-../id",
            "media/document-%2f",
            "media/payment-qr?redirect=https://example.invalid",
            "checkout/",
            "",
        ] {
            assert!(route(&format!("{base}{suffix}")).is_none());
        }
        assert!(route("/api/bookings/IUM-2026-X012345").is_none());
        assert_eq!(
            route(&format!("{base}travelers/1")).unwrap().1.method(),
            "PUT"
        );
    }
    #[test]
    fn mixed_room_composition_and_blank_projection() {
        let payload =
            json!({"input":{"travelers":{"adults":2,"children":1,"infants":1,"rooms":2}}});
        assert_eq!(
            composition(&payload, 4).unwrap(),
            ["adult", "adult", "child", "infant"]
        );
        assert!(composition(&payload, 5).is_none());
        assert!(composition(&Value::Null, 101).is_none());
        let first = traveler(&Value::Null, 1, "adult");
        assert_eq!(first["relationship"], "self");
        assert_eq!(first["hasPassport"], false);
        assert_eq!(first["passportIssueDate"], "");
    }
    #[test]
    fn traveler_never_controls_approval() {
        let mut body = json!({"firstName":" Name ","lastName":"Surname","gender":"female","relationship":"self","dateOfBirth":"2001-05-31","passportExpiryDate":"2028-01-01","nationality":"UZ","passportNumber":"AB123","phone":"123","emergencyPhone":"123","emergencyName":"Other","completed":true,"passport_object_key":"elsewhere"});
        let saved = form(&body, "2026-04-01").unwrap();
        assert_eq!(saved["firstName"], "Name");
        assert!(saved.get("completed").is_none() && saved.get("passport_object_key").is_none());
        body["dateOfBirth"] = json!("2001-02-29");
        assert!(form(&body, "2026-04-01").is_none());
    }
    #[test]
    fn sync_cannot_change_verified_identity_or_pricing() {
        let mut booking = json!({"totalUsd":700,"pilgrimProfile":{"email":"stored","emailVerifiedAt":"original"},"generatorTrace":{"id":"original"}});
        assert!(merge_profile(
            &mut booking,
            &json!({"totalUsd":1,"firstName":" Edited ","email":"replaced","emailVerifiedAt":"changed","generatorTrace":{"id":"changed"}})
        ));
        assert_eq!(booking["pilgrimProfile"]["firstName"], "Edited");
        assert_eq!(booking["pilgrimProfile"]["email"], "stored");
        assert_eq!(booking["totalUsd"], 700);
        assert_eq!(booking["generatorTrace"]["id"], "original");
    }
    #[test]
    fn booking_projection_omits_credentials() {
        let booking = public_booking(
            json!({"id":"123","accessToken":"secret","quoteProof":"private","pilgrimProfile":{"firstName":"name","email":"private","phone":"private"}}),
        );
        assert_eq!(
            booking,
            json!({"id":"123","pilgrimProfile":{"firstName":"name","lastName":"","telegram":"","whatsapp":""}})
        );
        let mut b = json!({});
        assert!(!merge_profile(
            &mut b,
            &json!({"generatorTrace":{"outbound":{"phoneVerifiedAt":"forged"}}})
        ));
    }
    #[test]
    fn reject_forged_upload_mime() {
        assert_eq!(
            image_extension("image/jpeg", &[255, 216, 255, 224, 255, 217]),
            Some("jpg")
        );
        assert_eq!(
            image_extension("image/png", &[255, 216, 255, 224, 255, 217]),
            None
        );
        assert_eq!(image_extension("image/heic", b"not a photo"), None);
        assert_eq!(image_extension("text/html", b"<script>"), None);
    }
}
