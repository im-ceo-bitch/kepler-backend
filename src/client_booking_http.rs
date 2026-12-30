//! Idempotent iOS guest checkout. Reserve proof + receipt atomically in HOTELS_DB,
//! insert booking + first event in BOOKINGS_DB, then finish the replayable projection.
use crate::{
    booking_identity,
    guest_contact_http::{self, Channel},
    quote_gateway_http as quote,
};
use kepler_identity::{guest::receipt, random_hex_32, sha256_hex};
use kepler_package::guest;
use kepler_pricing::{booking_quote, seal};
use serde_json::{json, Value};
use wasm_bindgen::JsValue;
use worker::{Env, Error, Request, Response, Result};

pub fn enabled(req: &Request, env: &Env) -> bool {
    crate::client_runtime::live(env) || !crate::PRODUCTION_READY
        && env
            .var("KEPLER_IOS_FIXTURE_MODE")
            .is_ok_and(|v| v.to_string() == "local-fixtures-v1")
        && req
            .url()
            .is_ok_and(|url| matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")))
}
pub fn fail(status: u16, e: &str) -> Result<Response> {
    let mut response = Response::from_json(&json!({"ok":false,"error":e}))?.with_status(status);
    let headers = response.headers_mut();
    headers.set("cache-control", "no-store")?;
    headers.set("x-content-type-options", "nosniff")?;
    headers.set("x-robots-tag", "noindex, nofollow")?;
    Ok(response)
}
pub fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
pub fn s(v: &str) -> JsValue {
    JsValue::from_str(v)
}
fn n(v: i64) -> JsValue {
    JsValue::from_f64(v as f64)
}
pub async fn read_body(
    req: &mut Request,
    max: usize,
) -> Result<std::result::Result<Value, Response>> {
    if req
        .headers()
        .get("content-length")?
        .and_then(|s| s.parse::<usize>().ok())
        .is_some_and(|n| n > max)
    {
        return Ok(Err(fail(413, "REQUEST_TOO_LARGE")?));
    }
    let raw = req.bytes().await?;
    if raw.len() > max {
        return Ok(Err(fail(413, "REQUEST_TOO_LARGE")?));
    }
    Ok(match serde_json::from_slice::<Value>(&raw) {
        Ok(v) if v.is_object() => Ok(v),
        _ => Err(fail(400, "INVALID_JSON")?),
    })
}
fn booking_id(year: &str) -> Result<String> {
    let random = random_hex_32().ok_or_else(|| Error::RustError("entropy unavailable".into()))?;
    let alphabet = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let tail: String = (0..14)
        .step_by(2)
        .map(|i| {
            alphabet[(u8::from_str_radix(&random[i..i + 2], 16).unwrap() & 31) as usize] as char
        })
        .collect();
    Ok(format!("IUM-{year}-{tail}"))
}
const INSERT:&str="INSERT INTO bookings(id,access_token_hash,status,created_at,updated_at,lang,plan_id,total_cents,per_pilgrim_cents,traveler_count,rooms,origin_code,outbound_destination,return_origin,start_date,end_date,flight_name,makkah_hotel,madinah_hotel,payload_json)
 VALUES(?1,?2,'AVAILABILITY_CHECK',?3,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18) ON CONFLICT(id) DO NOTHING";
const INITIAL_EVENT: &str =
    "INSERT INTO booking_events(booking_id,status,actor_type,actor_id,note,created_at)
 SELECT id,status,'client','guest','',created_at FROM bookings WHERE id=?1 AND access_token_hash=?2
 AND NOT EXISTS(SELECT 1 FROM booking_events WHERE booking_id=?1)";
pub async fn dispatch(mut req: Request, env: &Env) -> Result<Response> {
    let body = match read_body(&mut req, 160 * 1024).await? {
        Ok(v) => v,
        Err(r) => return Ok(r),
    };
    let lang = field(&body, "lang");
    let b = &body["booking"];
    let intent = &body["notificationIntent"];
    let proof = field(intent, "verificationToken");
    let request = field(intent, "requestID");
    if !guest::uuid(request)
        || intent["event"] != "booking_created"
        || !guest::proof(proof)
        || lang.is_empty()
        || lang.len() > 24
        || !lang
            .bytes()
            .all(|x| x.is_ascii_alphanumeric() || matches!(x, b'-' | b'_'))
    {
        return fail(400, "BOOKING_INTENT_INVALID");
    }
    let Some(channel) = Channel::parse(field(intent, "contactChannel")) else {
        return fail(400, "BOOKING_CHANNEL_INVALID");
    };
    let Some(contact) = channel.normalize(field(intent, "contact")) else {
        return fail(400, "BOOKING_CONTACT_INVALID");
    };
    let sealed = field(&body, "quoteProof");
    if sealed.is_empty() || sealed.len() > 80000 {
        return fail(400, "QUOTE_PROOF_REQUIRED");
    }
    let (now, stamp) = quote::clock()?;
    let key = match quote::key(env, true) {
        Ok(k) => k,
        Err(e) => return fail(503, e),
    };
    let snap = match seal::unseal(sealed, &key, now) {
        Ok(v) => v,
        Err(e) => return fail(if e == "QUOTE_EXPIRED" { 409 } else { 400 }, e),
    };
    let t = &snap["context"]["travelers"];
    let approved =
        if t["adults"].as_u64().unwrap_or(0) > t["rooms"].as_u64().unwrap_or(0).saturating_mul(5) {
            quote::verify_approval(
                env,
                &snap["roomApproval"],
                t,
                snap["nuiteeRooms"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
            )
            .await?
        } else {
            false
        };
    if let Err(e) = booking_quote::verify_booking(b, &snap, approved) {
        return fail(409, e);
    }
    let mut draft = match guest::payload(b, &snap) {
        Ok(v) => v,
        Err(e) => return fail(409, e),
    };
    let bookings = env.d1("BOOKINGS_DB")?;
    let hotels = env.d1("HOTELS_DB")?;
    let generated = booking_id(&stamp[..4])?;
    let hash = sha256_hex(proof);
    let fingerprint = sha256_hex(&json!([lang, draft, sha256_hex(sealed)]).to_string());
    let table = channel.table();
    let col = channel.key();
    let qid = field(&snap, "quoteId");
    // The second and third statements also constrain the receipt identifiers.
    // A conflict on a different request/quote never spends the incoming proof.
    let reserve=format!("INSERT INTO ios_booking_claims(request_id,booking_id,proof_hash,quote_id,fingerprint,created_at)
 SELECT ?1,?2,?3,?4,?5,?6 FROM {table} WHERE verification_token_hash=?3 AND {col}=?7 AND verified_at IS NOT NULL
 AND proof_expires_at>?6 AND consumed_at IS NULL AND booking_id IS NULL ON CONFLICT DO NOTHING");
    let claim=format!("UPDATE {table} SET consumed_at=?1,booking_id=?2 WHERE verification_token_hash=?3 AND {col}=?4
 AND verified_at IS NOT NULL AND proof_expires_at>?1 AND consumed_at IS NULL AND booking_id IS NULL
 AND EXISTS(SELECT 1 FROM ios_booking_claims WHERE request_id=?5 AND booking_id=?2 AND proof_hash=?3 AND fingerprint=?6)");
    let recover=format!("SELECT r.booking_id,r.created_at,p.verified_at,p.{col} AS contact FROM ios_booking_claims r JOIN {table} p
 ON p.verification_token_hash=r.proof_hash AND p.booking_id=r.booking_id WHERE r.request_id=?1 AND r.proof_hash=?2
 AND r.quote_id=?3 AND r.fingerprint=?4 AND p.{col}=?5 AND p.proof_expires_at>?6 AND p.consumed_at IS NOT NULL");
    let results = hotels
        .batch(vec![
            hotels.prepare(&reserve).bind(&[
                s(request),
                s(&generated),
                s(&hash),
                s(qid),
                s(&fingerprint),
                s(&stamp),
                s(&contact),
            ])?,
            hotels.prepare(&claim).bind(&[
                s(&stamp),
                s(&generated),
                s(&hash),
                s(&contact),
                s(request),
                s(&fingerprint),
            ])?,
            hotels.prepare(&recover).bind(&[
                s(request),
                s(&hash),
                s(qid),
                s(&fingerprint),
                s(&contact),
                s(&stamp),
            ])?,
        ])
        .await?;
    let Some(row) = results[2].results::<Value>()?.into_iter().next() else {
        return fail(409, "BOOKING_CLAIM_REJECTED");
    };
    let id = field(&row, "booking_id");
    let created = field(&row, "created_at");
    let token = receipt(&key, id, request, proof);
    let token_hash = sha256_hex(&token);
    channel.project(
        &mut draft,
        field(&row, "contact"),
        field(&row, "verified_at"),
    );
    let count = ["adults", "children", "infants"]
        .iter()
        .filter_map(|k| t[*k].as_i64())
        .sum::<i64>();
    let input = &draft["input"];
    let r = &draft["route"];
    let h = &draft["hotelNames"];
    let args = [
        s(id),
        s(&token_hash),
        s(created),
        s(lang),
        s(field(&draft, "planId")),
        n(guest::cents(&draft["totalUsd"]).unwrap()),
        n(guest::cents(&draft["perPilgrimUsd"]).unwrap()),
        n(count),
        n(t["rooms"].as_i64().unwrap_or(0)),
        s(field(r, "originCode")),
        s(field(r, "outboundDestination")),
        s(field(r, "returnOrigin")),
        s(field(input, "startDate")),
        s(field(input, "endDate")),
        s(field(&draft, "flight")),
        s(field(h, "makkah")),
        s(field(h, "madinah")),
        s(&draft.to_string()),
    ];
    let device = field(intent, "pushDeviceToken").trim().to_ascii_lowercase();
    let mode = field(intent, "soundMode");
    let topic = crate::notification_sound::PILGRIM_TOPIC;
    let environment = crate::notification_sound::environment(field(intent, "pushEnvironment"));
    let registered = field(intent, "appBundleID") == topic
        && device.len() == 64
        && crate::notification_sound::valid_token(&device);
    let request_hash = sha256_hex(
        &json!([
            request.to_ascii_lowercase(),
            hash,
            field(intent, "contactChannel"),
            contact,
            sealed,
            b
        ])
        .to_string(),
    );
    bookings
        .batch(vec![
            bookings.prepare(INSERT).bind(&args)?,
            bookings
                .prepare(INITIAL_EVENT)
                .bind(&[s(id), s(&token_hash)])?,
            bookings.prepare(crate::client_delivery::CREATION).bind(&[
                s(id),
                s(&token_hash),
                s(&request_hash),
                s(field(intent, "contactChannel")),
                s(lang),
                if registered {
                    s(&device)
                } else {
                    JsValue::NULL
                },
                s(environment),
                s(created),
            ])?,
        ])
        .await?;
    if registered && crate::notification_sound::valid_mode(mode) {
        crate::notification_sound::d1::seed(&hotels, &device, topic, environment, mode, &stamp)
            .await;
    }
    let Some(auth) = booking_identity::authorize_booking(&bookings, id, &token).await? else {
        return fail(409, "BOOKING_CONFLICT");
    };
    if let Err(e) = quote::attach(&hotels, id, &snap, &stamp).await? {
        return fail(409, e);
    }
    if channel == Channel::Email {
        guest_contact_http::subscribe(
            &hotels,
            id,
            field(&row, "contact"),
            lang,
            field(&row, "verified_at"),
        )
        .await?;
    }
    if booking_identity::sync_booking_trip(&bookings, &hotels, &auth)
        .await?
        .is_none()
    {
        return fail(409, "TRIP_UNAVAILABLE");
    }
    hotels.prepare("UPDATE ios_booking_claims SET completed_at=COALESCE(completed_at,?1) WHERE booking_id=?2").bind(&[s(&stamp),s(id)])?.run().await?;
    let result = kepler_package::checkout::public_booking(auth.data);
    Response::from_json(&json!({"ok":true,"booking":result,"accessToken":token}))
}
