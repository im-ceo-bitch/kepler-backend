//! Booking-holder submission for manual review. No automatic identity decisions.
//! The private passport object and full document number never leave this adapter.
use crate::{
    business_http::{fail, query},
    client_booking_http, registration_http,
    storage::Storage,
};
use kepler_identity::{client_care::text, random_token};
use serde_json::{json, Value};
use worker::{Env, Error, Request, Response, Result};

const ROOT: &str = "/api/catalog/hotels/client/trips/";
fn parse(path: &str) -> Option<(&str, bool)> {
    let (id, op) = path.strip_prefix(ROOT)?.split_once('/')?;
    if !crate::quote_gateway_http::valid_booking_id(id) {
        return None;
    }
    match op {
        "security" => Some((id, false)),
        "security/passport" => Some((id, true)),
        _ => None,
    }
}
pub fn is_path(path: &str) -> bool {
    parse(path).is_some()
}

// The booking proof is checked independently in BOOKINGS_DB. Bind the owner
// again in HOTELS_DB on every operation, including after asynchronous R2 I/O.
const STATE: &str = r#"SELECT t.status AS trip_status,s.id,s.status,s.first_name,s.last_name,
    s.passport_last4,s.passport_object_key,s.review_note,s.submitted_at,s.updated_at,
    c.verification_method,c.status AS decision
    FROM pilgrim_trips t
    LEFT JOIN iumrah_security_submissions s ON s.booking_id=t.booking_id
    LEFT JOIN iumrah_identity_confirmations c ON c.booking_id=t.booking_id
    WHERE t.booking_id=?1 AND t.pilgrim_id=?2 AND (s.id IS NULL OR s.pilgrim_id=?2)
      AND NOT EXISTS(SELECT 1 FROM booking_tombstones d WHERE d.booking_id=?1)"#;
const PHOTO: &str = r#"INSERT INTO iumrah_security_submissions(
    id,booking_id,pilgrim_id,passport_object_key,passport_content_type,created_at,updated_at)
    SELECT ?3,t.booking_id,t.pilgrim_id,?4,?5,?6,?6 FROM pilgrim_trips t
    WHERE t.booking_id=?1 AND t.pilgrim_id=?2 AND t.status IN ('payment_pending','booking_confirmed')
      AND NOT EXISTS(SELECT 1 FROM booking_tombstones d WHERE d.booking_id=?1)
      AND NOT EXISTS(SELECT 1 FROM iumrah_identity_confirmations c WHERE c.booking_id=?1
        AND c.status IN ('confirmed','manual_review','submitted'))
      AND COALESCE((SELECT id FROM iumrah_security_submissions WHERE booking_id=?1),'')=?7
    ON CONFLICT(booking_id) DO UPDATE SET
      passport_object_key=excluded.passport_object_key,passport_content_type=excluded.passport_content_type,
      updated_at=excluded.updated_at
    WHERE pilgrim_id=?2 AND status IN ('draft','rejected','needs_resubmission')
      AND COALESCE(passport_object_key,'')=?8 AND updated_at=?9
    RETURNING id"#;
const SUBMIT: &str = r#"UPDATE iumrah_security_submissions SET
    first_name=?3,last_name=?4,passport_number=?5,passport_last4=?6,status='submitted',
    identity_fingerprint='',reviewed_at=NULL,reviewed_by=NULL,review_note='',submitted_at=?7,updated_at=?7
    WHERE booking_id=?1 AND pilgrim_id=?2 AND passport_object_key=?8 AND updated_at=?9
      AND status IN ('draft','rejected','needs_resubmission')
      AND EXISTS(SELECT 1 FROM pilgrim_trips t WHERE t.booking_id=?1 AND t.pilgrim_id=?2
        AND t.status IN ('payment_pending','booking_confirmed'))
      AND NOT EXISTS(SELECT 1 FROM booking_tombstones d WHERE d.booking_id=?1)
      AND NOT EXISTS(SELECT 1 FROM iumrah_identity_confirmations c WHERE c.booking_id=?1
        AND c.status IN ('confirmed','manual_review','submitted'))
    RETURNING id"#;

fn valid_name(name: &str) -> bool {
    (2..=80).contains(&name.chars().count())
        && name
            .chars()
            .all(|c| c.is_alphabetic() || matches!(c, ' ' | '-' | '\'' | '’'))
}
fn editable(row: &Value) -> bool {
    matches!(
        text(row, "trip_status"),
        "payment_pending" | "booking_confirmed"
    ) && matches!(
        text(row, "status"),
        "" | "draft" | "rejected" | "needs_resubmission"
    ) && !matches!(
        text(row, "decision"),
        "confirmed" | "manual_review" | "submitted"
    )
}
fn private_key(id: &str, key: &str) -> bool {
    key.strip_prefix(&format!("security/{id}/"))
        .is_some_and(|name| !name.is_empty() && !name.contains('/') && !name.contains(".."))
}

fn reply(id: &str, row: &Value) -> Result<Response> {
    let confirmation = if row["id"].is_null() {
        Value::Null
    } else {
        json!({"bookingID":id,"status":text(row,"status"),"firstName":text(row,"first_name"),
        "lastName":text(row,"last_name"),"passportLast4":text(row,"passport_last4").chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect::<String>(),
        "verificationMethod":row["verification_method"].as_str().unwrap_or("business_manual_passport_review"),
        "reusedIdentity":false,"hasPassportPhoto":!text(row,"passport_object_key").is_empty(),
        "reviewNote":text(row,"review_note"),"submittedAt":text(row,"submitted_at"),"updatedAt":text(row,"updated_at")})
    };
    let mut response = Response::from_json(&json!({"ok":true,"confirmation":confirmation}))?;
    response
        .headers_mut()
        .set("cache-control", "private, no-store")?;
    Ok(response)
}
pub async fn dispatch(mut req: Request, env: &Env) -> Result<Response> {
    if !client_booking_http::enabled(&req, env) {
        return fail(503, "IDENTITY_PREVIEW_DISABLED");
    }
    let path = req.path();
    let Some((id, photo)) = parse(&path) else {
        return fail(404, "NOT_FOUND");
    };
    let method = req.method().to_string();
    if !matches!(
        (photo, method.as_str()),
        (true, "POST") | (false, "GET" | "PUT")
    ) {
        let mut r = fail(405, "METHOD_NOT_ALLOWED")?;
        r.headers_mut()
            .set("allow", if photo { "POST" } else { "GET, PUT" })?;
        return Ok(r);
    }
    let storage = Storage::new(env);
    let db = storage.hotels()?;
    let pid = match registration_http::booking_owner(&req, env, &db, id).await? {
        Ok(p) => p.to_string(),
        Err((status, code)) => return fail(status, code),
    };
    let Some(row) = query(&db, STATE, &[id, &pid])?.first::<Value>(None).await? else {
        return fail(403, "BOOKING_ACCESS_DENIED");
    };
    if method == "GET" {
        return reply(id, &row);
    }
    if !editable(&row) {
        return fail(409, "IDENTITY_CONFIRMATION_NOT_AVAILABLE");
    }
    let old = text(&row, "passport_object_key");
    let revision = text(&row, "updated_at");
    let now = js_sys::Date::new_0()
        .to_iso_string()
        .as_string()
        .ok_or_else(|| Error::RustError("clock".into()))?;
    let content_type = req.headers().get("content-type")?.unwrap_or_default();
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let size = req
        .headers()
        .get("content-length")?
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    let limit = if photo { 12_000_000 } else { 8192 };
    if !(1..=limit).contains(&size) {
        return fail(413, "INVALID_SIZE");
    }
    let bytes = req.bytes().await?;
    if bytes.len() != size {
        return fail(400, "INVALID_SIZE");
    }
    if photo {
        let Some(ext) = kepler_package::checkout::image_extension(&mime, &bytes) else {
            return fail(415, "INVALID_IMAGE");
        };
        let key = format!(
            "security/{id}/{}.{}",
            random_token().ok_or_else(|| Error::RustError("entropy".into()))?,
            ext
        );
        let submission = random_token().ok_or_else(|| Error::RustError("entropy".into()))?;
        let bucket = storage.passports()?;
        bucket.put(&key, bytes).execute().await?;
        // Clean up only on a definite lost race. D1 transport failures can occur after commit.
        if query(
            &db,
            PHOTO,
            &[
                id,
                &pid,
                &submission,
                &key,
                &mime,
                &now,
                text(&row, "id"),
                old,
                revision,
            ],
        )?
        .first::<Value>(None)
        .await?
        .is_none()
        {
            bucket.delete(&key).await?;
            return fail(409, "BOOKING_CHANGED");
        }
        if private_key(id, old) && old != key {
            bucket.delete(old).await?;
        }
    } else {
        if mime != "application/json" {
            return fail(415, "JSON_REQUIRED");
        }
        let Ok(body) = serde_json::from_slice::<Value>(&bytes) else {
            return fail(400, "INVALID_JSON");
        };
        let first = text(&body, "firstName").trim();
        let last = text(&body, "lastName").trim();
        let number = text(&body, "passportNumber").to_uppercase();
        let length = number.chars().count();
        if body["holderConfirmed"] != true
            || !valid_name(first)
            || !valid_name(last)
            || !(5..=20).contains(&length)
            || !number.chars().all(char::is_alphanumeric)
        {
            return fail(422, "INVALID_IDENTITY_SUBMISSION");
        }
        if !private_key(id, old) || storage.passports()?.head(old).await?.is_none() {
            return fail(409, "IDENTITY_PASSPORT_PHOTO_REQUIRED");
        }
        let tail = number.chars().skip(length - 4).collect::<String>();
        if query(
            &db,
            SUBMIT,
            &[id, &pid, first, last, &number, &tail, &now, old, revision],
        )?
        .first::<Value>(None)
        .await?
        .is_none()
        {
            return fail(409, "BOOKING_CHANGED");
        }
    }
    let Some(saved) = query(&db, STATE, &[id, &pid])?.first::<Value>(None).await? else {
        return fail(409, "BOOKING_CHANGED");
    };
    reply(id, &saved)
}
