//! One-use guest contact proofs. The grants are live-bound to the current primary token and contact.
use kepler_identity::sha256_hex;
use serde_json::{json, Value};
use wasm_bindgen::JsValue;
use worker::{D1Database, Env, Request, Response, Result};
pub const EMAIL_PROOF:&str="SELECT email AS contact FROM iumrah_guest_booking_email_challenges WHERE verification_token_hash=? AND consumed_at IS NULL AND verified_at IS NOT NULL AND proof_expires_at>? LIMIT 1";
pub const SMS_PROOF:&str="SELECT phone AS contact FROM iumrah_guest_booking_phone_challenges WHERE verification_token_hash=? AND consumed_at IS NULL AND verified_at IS NOT NULL AND proof_expires_at>? LIMIT 1";
pub const EMAIL_CLAIM:&str="UPDATE iumrah_guest_booking_email_challenges SET consumed_at=?,booking_id=? WHERE verification_token_hash=? AND consumed_at IS NULL AND verified_at IS NOT NULL AND proof_expires_at>?";
pub const SMS_CLAIM:&str="UPDATE iumrah_guest_booking_phone_challenges SET consumed_at=?,booking_id=? WHERE verification_token_hash=? AND consumed_at IS NULL AND verified_at IS NOT NULL AND proof_expires_at>?";
pub const TRIP_ID: &str = "SELECT booking_id FROM pilgrim_trips WHERE booking_id=? LIMIT 1";
pub const TRIP_NUMBER: &str = "SELECT booking_id FROM pilgrim_trips WHERE booking_number=? LIMIT 1";
pub const BOOKING:&str="SELECT id,access_token_hash,payload_json,status,created_at,updated_at FROM bookings WHERE id=? LIMIT 1";
pub const GRANTS:&str="CREATE TABLE IF NOT EXISTS booking_device_grants_v3(booking_id TEXT NOT NULL,token_hash TEXT NOT NULL PRIMARY KEY,primary_hash TEXT NOT NULL,channel TEXT NOT NULL,contact TEXT NOT NULL,created_at TEXT NOT NULL,revoked_at TEXT)";
pub const ISSUE:&str="INSERT INTO booking_device_grants_v3(booking_id,token_hash,primary_hash,channel,contact,created_at) VALUES(?,?,?,?,?,?)";
fn s(v: &str) -> JsValue {
    JsValue::from_str(v)
}
fn err(status: u16, error: &str) -> Result<Response> {
    Ok(Response::from_json(&json!({"ok":false,"error":error}))?.with_status(status))
}
fn invalid() -> Result<Response> {
    err(403, "BOOKING_RECOVERY_INVALID")
}
pub fn is_path(p: &str) -> bool {
    p == "/api/package/booking-contact/recover"
}
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}
pub fn valid_contact(p: &Value, channel: &str, contact: &str) -> bool {
    let guest = p["guestCheckout"] == true;
    match channel {
        "email" => {
            (guest || truthy(&p["emailVerifiedAt"]))
                && p["email"].as_str().unwrap_or("").trim().to_lowercase() == contact
        }
        "sms" => {
            (guest || truthy(&p["phoneVerifiedAt"])) && p["phone"].as_str().unwrap_or("") == contact
        }
        _ => false,
    }
}
pub async fn grant_hash(db: &D1Database, id: &str, hash: &str) -> Result<Option<String>> {
    let grant = match db
        .prepare(crate::registration_http::BOOKING_GRANT)
        .bind(&[s(id), s(hash)])?
        .first::<Value>(None)
        .await
    {
        Ok(v) => v,
        Err(e) if e.to_string().contains("no such table") => None,
        Err(e) => return Err(e),
    };
    let Some(grant) = grant else { return Ok(None) };
    let payload: Value = serde_json::from_str(grant["payload_json"].as_str().unwrap_or("{}"))
        .map_err(|_| worker::Error::RustError("BOOKING_JSON_INVALID".into()))?;
    Ok(
        if valid_contact(
            &payload["pilgrimProfile"],
            grant["channel"].as_str().unwrap_or(""),
            grant["contact"].as_str().unwrap_or(""),
        ) {
            grant["access_token_hash"].as_str().map(str::to_owned)
        } else {
            None
        },
    )
}
pub async fn read(db: &D1Database, sql: &str, id: &str, hash: &str) -> Result<Option<Value>> {
    let primary = db
        .prepare(sql)
        .bind(&[s(id), s(hash)])?
        .first::<Value>(None)
        .await?;
    if primary.is_some() {
        return Ok(primary);
    }
    let Some(alternate) = grant_hash(db, id, hash).await? else {
        return Ok(None);
    };
    db.prepare(sql)
        .bind(&[s(id), s(&alternate)])?
        .first::<Value>(None)
        .await
}
pub fn fixture(env: &Env) -> bool {
    env.var("KEPLER_IDENTITY_FIXTURE_MODE")
        .ok()
        .map(|v| v.to_string())
        .as_deref()
        == Some("local-fixtures-v1")
}
pub async fn dispatch(mut req: Request, env: &Env) -> Result<Response> {
    if req.method().to_string() != "POST" {
        return err(405, "METHOD_NOT_ALLOWED");
    }
    if !fixture(env) {
        return err(503, "IDENTITY_PREVIEW_DISABLED");
    }
    let (Ok(db), Ok(bookings)) = (env.d1("HOTELS_DB"), env.d1("BOOKINGS_DB")) else {
        return err(503, "BOOKING_RECOVERY_UNAVAILABLE");
    };
    let bytes = req.bytes().await?;
    if bytes.len() > 16384 {
        return err(400, "BOOKING_RECOVERY_INVALID");
    }
    let p: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    let num = kepler_identity::legacy_hotel::js_string(&p["bookingNumber"]);
    let num = num
        .trim()
        .strip_prefix('#')
        .unwrap_or(num.trim())
        .to_uppercase();
    let proof = p["verificationToken"].as_str().unwrap_or("");
    let channel = p["channel"].as_str().unwrap_or("");
    let b = num.as_bytes();
    let full = b.len() == 16
        && b.starts_with(b"IUM-")
        && b[4..8].iter().all(u8::is_ascii_digit)
        && b[8] == b'-'
        && b[9..]
            .iter()
            .all(|c| c.is_ascii_uppercase() || matches!(*c, b'2'..=b'9'));
    let numeric = (4..=9).contains(&b.len()) && b.iter().all(u8::is_ascii_digit);
    if !(full || numeric)
        || !matches!(channel, "email" | "sms")
        || proof.len() != 64
        || !proof
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    {
        return err(400, "BOOKING_RECOVERY_INVALID");
    }
    let h = sha256_hex(proof);
    let now = js_sys::Date::new_0()
        .to_iso_string()
        .as_string()
        .ok_or_else(|| worker::Error::RustError("clock unavailable".into()))?;
    let (select, claim) = if channel == "email" {
        (EMAIL_PROOF, EMAIL_CLAIM)
    } else {
        (SMS_PROOF, SMS_CLAIM)
    };
    let Some(verified) = db
        .prepare(select)
        .bind(&[s(&h), s(&now)])?
        .first::<Value>(None)
        .await?
    else {
        return invalid();
    };
    let contact = verified["contact"].as_str().unwrap_or("");
    let token = kepler_identity::random_hex_32()
        .ok_or_else(|| worker::Error::RustError("entropy unavailable".into()))?;
    let claim_id = format!(
        "recovery:{}",
        kepler_identity::random_token()
            .ok_or_else(|| worker::Error::RustError("entropy unavailable".into()))?
    );
    let changes = db
        .prepare(claim)
        .bind(&[s(&now), s(&claim_id), s(&h), s(&now)])?
        .run()
        .await?
        .meta()?
        .and_then(|m| m.changes)
        .unwrap_or(0);
    if changes != 1 {
        return invalid();
    }
    let (sql, arg) = if full {
        (TRIP_ID, s(&num))
    } else {
        (
            TRIP_NUMBER,
            JsValue::from_f64(num.parse::<f64>().unwrap_or(0.)),
        )
    };
    let Some(trip) = db.prepare(sql).bind(&[arg])?.first::<Value>(None).await? else {
        return invalid();
    };
    let Some(row) = bookings
        .prepare(BOOKING)
        .bind(&[s(trip["booking_id"].as_str().unwrap_or(""))])?
        .first::<Value>(None)
        .await?
    else {
        return invalid();
    };
    let mut payload: Value = serde_json::from_str(row["payload_json"].as_str().unwrap_or("{}"))
        .map_err(|_| worker::Error::RustError("BOOKING_JSON_INVALID".into()))?;
    if !valid_contact(&payload["pilgrimProfile"], channel, contact) {
        return invalid();
    }
    let id = row["id"].as_str().unwrap_or("");
    let th = sha256_hex(&token);
    bookings.prepare(GRANTS).run().await?;
    bookings
        .prepare(ISSUE)
        .bind(&[
            s(id),
            s(&th),
            s(row["access_token_hash"].as_str().unwrap_or("")),
            s(channel),
            s(contact),
            s(&now),
        ])?
        .run()
        .await?;
    if grant_hash(&bookings, id, &th).await?.is_none() {
        return invalid();
    }
    if !payload.is_object() {
        payload = json!({})
    }
    for (k, col) in [
        ("id", "id"),
        ("status", "status"),
        ("createdAt", "created_at"),
        ("updatedAt", "updated_at"),
    ] {
        payload[k] = row[col].clone()
    }
    Response::from_json(&json!({"ok":true,"accessToken":token,"booking":payload}))
}
