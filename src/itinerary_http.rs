use kepler_identity::{bearer, sha256_hex};
use serde_json::{json, Value};
use wasm_bindgen::JsValue;
use worker::{Env, Request, Response, Result};
const PREFIX: &str = "/api/package/booking/";
const SUFFIX: &str = "/itinerary";
pub const BOOKING: &str =
    "SELECT payload_json FROM bookings WHERE id=?1 AND access_token_hash=?2 LIMIT 1";
pub const OWNED: &str =
    "SELECT booking_id FROM pilgrim_trips WHERE booking_id=?1 AND pilgrim_id=?2 LIMIT 1";
pub const PAYLOAD: &str = "SELECT payload_json FROM bookings WHERE id=?1 LIMIT 1";
fn s(v: &str) -> JsValue {
    JsValue::from_str(v)
}
fn id(p: &str) -> Option<&str> {
    let id = p.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    let b = id.as_bytes();
    (b.len() == 16
        && b.starts_with(b"IUM-")
        && b[4..8].iter().all(u8::is_ascii_digit)
        && b[8] == b'-'
        && b[9..]
            .iter()
            .all(|c| c.is_ascii_uppercase() || matches!(*c, b'2'..=b'9')))
    .then_some(id)
}
pub fn is_path(p: &str) -> bool {
    id(p).is_some()
}
fn err(status: u16, error: &str) -> Result<Response> {
    Ok(Response::from_json(&json!({"ok":false,"error":error}))?.with_status(status))
}
pub async fn dispatch(req: &Request, env: &Env) -> Result<Response> {
    if req.method().to_string() != "GET" {
        return err(405, "METHOD_NOT_ALLOWED");
    }
    if !crate::booking_recovery_http::fixture(env) {
        return err(503, "IDENTITY_PREVIEW_DISABLED");
    }
    let path = req.path();
    let id = id(&path).unwrap_or("");
    let Ok(db) = env.d1("BOOKINGS_DB") else {
        return err(503, "BOOKING_DB_NOT_CONFIGURED");
    };
    let token = req.headers().get("x-booking-token")?.unwrap_or_default();
    let token = token.trim();
    let mut row = None;
    if (24..=128).contains(&token.encode_utf16().count()) {
        row = crate::booking_recovery_http::read(&db, BOOKING, id, &sha256_hex(token)).await?
    }
    if row.is_none() {
        if let (Some(token), Ok(hotels)) = (
            bearer(&req.headers().get("authorization")?.unwrap_or_default()),
            env.d1("HOTELS_DB"),
        ) {
            let now = js_sys::Date::new_0()
                .to_iso_string()
                .as_string()
                .ok_or_else(|| worker::Error::RustError("clock unavailable".into()))?;
            if let Some(session) = hotels
                .prepare(crate::care_http::ACCOUNT)
                .bind(&[s(&sha256_hex(token)), s(&now)])?
                .first::<Value>(None)
                .await?
            {
                if let Some(pid) = session["pilgrim_id"].as_f64().filter(|n| *n > 0.) {
                    if hotels
                        .prepare(OWNED)
                        .bind(&[s(id), JsValue::from_f64(pid)])?
                        .first::<Value>(None)
                        .await?
                        .is_some()
                    {
                        row = db
                            .prepare(PAYLOAD)
                            .bind(&[s(id)])?
                            .first::<Value>(None)
                            .await?;
                    }
                }
            }
        }
    }
    let Some(row) = row else {
        return err(401, "BOOKING_AUTH_INVALID");
    };
    let booking: Value = serde_json::from_str(row["payload_json"].as_str().unwrap_or("{}"))
        .map_err(|_| worker::Error::RustError("BOOKING_JSON_INVALID".into()))?;
    let src = if booking["booking"].is_object() {
        &booking["booking"]
    } else {
        &booking
    };
    let lang = req
        .url()?
        .query_pairs()
        .find(|(k, _)| k == "lang")
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default();
    let today = js_sys::Date::new_0()
        .to_iso_string()
        .as_string()
        .and_then(|v| chrono::DateTime::parse_from_rfc3339(&v).ok())
        .map(|v| v.date_naive())
        .ok_or_else(|| worker::Error::RustError("clock unavailable".into()))?;
    match kepler_package::itinerary::build(id, src, &lang, today) {
        Ok(p) => Response::from_json(
            &json!({"ok":true,"bookingID":id,"timezone":"Asia/Riyadh","stayPlan":p["stayPlan"],"items":p["items"]}),
        ),
        Err(code) => err(500, code),
    }
}
