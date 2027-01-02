#![warn(dead_code, unused_imports)]
// Pilot entry point. Device-facing routes are GET-only. The private POST
// dispatcher is the sole writer and has access only to the two pilot databases.
use crate::{booking_identity as booking, client_booking_http::fail, hotel_trip_http};
use kepler_flight::{matching_detail, DetailQuery};
use serde_json::{json, Value};
use wasm_bindgen::JsValue;
use worker::{event, Context, Env, Request, Response, Result};

fn s(text: &str) -> JsValue {
    JsValue::from_str(text)
}

async fn flight(req: &Request, env: &Env) -> Result<Response> {
    let url = req.url()?;
    let get = |key: &str| {
        url.query_pairs()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default()
    };
    let Some(q) = DetailQuery::parse(
        &get("number"),
        &get("date"),
        &get("origin"),
        &get("destination"),
        &get("time"),
    ) else {
        return fail(400, "INVALID_FLIGHT");
    };
    let row = env
        .d1("FLIGHTS_DB")?
        .prepare(include_str!("flight.sql"))
        .bind(&[
            s(&q.number),
            s(&q.date),
            s(&q.time),
            s(&q.origin),
            s(&q.destination),
        ])?
        .first::<Value>(None)
        .await?;
    if let Some(data) = row {
        let raw = data["payload_json"].as_str().unwrap_or_default();
        if raw.len() <= 262144 {
            if let Ok(items) = serde_json::from_str::<Value>(raw) {
                if let Some(detail) = matching_detail(&items, &q, js_sys::Date::now() as i64) {
                    return Response::from_json(&json!({
                        "detail":detail,"observedAt":data["observed_at"],"source":"pilot_snapshot"
                    }));
                }
            }
        }
    }
    Response::from_json(&json!({"detail":null,"reason":"no_match","stale":true}))
}

#[event(fetch)]
pub async fn main(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    let url = req.url()?;
    if req.method() == worker::Method::Post
        && url.origin().ascii_serialization() == "https://kepler-internal.invalid"
        && url.query().is_none()
    {
        return crate::pilot_checkout::dispatch(req, &env).await;
    }
    if req.method().to_string() != "GET"
        || !crate::client_runtime::live(&env)
        || url.origin().ascii_serialization() != "https://kepler-pilot.iumrah.app"
        || req.headers().get("x-iumrah-client")?.as_deref() != Some("ios-rust-2.1")
        || req.headers().get("authorization")?.is_some()
    {
        return fail(404, "NOT_FOUND");
    }
    let path = req.path();
    let parts: Vec<_> = path.split('/').collect();
    let (id, op) = match parts.as_slice() {
        ["", "api", "catalog", "hotels"]
        | ["", "api", "catalog", "hotels", _]
        | ["", "api", "catalog", "hotels", _, "images", _]
        | ["", "api", "package", "hotel", _, "room-categories"] => {
            return crate::hotel_http::dispatch(req, &env).await;
        }
        ["", "api", "package", "flights", "detail"] => return flight(&req, &env).await,
        ["", "api", "bookings", id] => (*id, "booking"),
        ["", "api", "catalog", "hotels", "client", "trips", id] => (*id, "trip"),
        ["", "api", "catalog", "hotels", "client", "trips", id, "itinerary"] => (*id, "itinerary"),
        ["", "api", "catalog", "hotels", "client", "chats", id, "messages"] => (*id, "chat"),
        _ => return fail(404, "NOT_FOUND"),
    };
    let token = req.headers().get("x-booking-token")?.unwrap_or_default();
    // The preloaded in-trip demo uses a 32-byte base64url secret.
    // New guest receipts use the standard Kepler 64-hex format.
    let dynamic = env.var("PILOT_SUBJECT").ok();
    if env.var("PILOT_BOOKING_ID")?.to_string() != id
        || if dynamic.is_some() {
            !kepler_package::guest::proof(&token)
        } else {
            token.len() != 43
        }
    {
        return fail(403, "ACCESS_DENIED");
    }
    let hotels = env.d1("HOTELS_DB")?;
    let bookings = env.d1("BOOKINGS_DB")?;
    if let Some(subject) = &dynamic {
        if hotels
            .prepare(crate::pilot_checkout::SCOPE)
            .bind(&[s(id), s(&subject.to_string())])?
            .first::<Value>(None)
            .await?
            .is_none()
        {
            return fail(403, "ACCESS_DENIED");
        }
    }
    let Some(guest) = bookings
        .prepare(if dynamic.is_some() {
            include_str!("order-guest.sql")
        } else {
            include_str!("guest.sql")
        })
        .bind(&[s(id), s(&kepler_identity::sha256_hex(&token))])?
        .first::<Value>(None)
        .await?
    else {
        return fail(403, "ACCESS_DENIED");
    };
    if hotels
        .prepare(booking::TOMBSTONE)
        .bind(&[s(id)])?
        .first::<Value>(None)
        .await?
        .is_some()
    {
        return fail(403, "ACCESS_DENIED");
    }
    let Some(trip) = booking::read_trip(&hotels, id).await? else {
        return fail(403, "ACCESS_DENIED");
    };
    if trip["status"]
        != if dynamic.is_some() {
            "availability_check"
        } else {
            "in_trip"
        }
        || trip["booking_id"] != id
        || !trip["pilgrim_id"].as_u64().is_some_and(|v| v > 0)
        || !trip["booking_number"].as_u64().is_some_and(|v| v > 0)
    {
        return fail(403, "ACCESS_DENIED");
    }
    match op {
        "booking" => {
            let Some(authorized) = booking::authorize_booking(&bookings, id, &token).await? else {
                return fail(403, "ACCESS_DENIED");
            };
            let mut data = kepler_package::checkout::public_booking(authorized.data);
            if let Some(fields) = data.as_object_mut() {
                fields.remove("pilgrimProfile");
                fields.remove("customization");
            }
            Response::from_json(
                &json!({"ok":true, "booking":data, "pilotExpiresAt":guest["pilotExpiresAt"],
                                         "observedAt":guest["observedAt"]}),
            )
        }
        "trip" => {
            let mut snapshot = hotel_trip_http::trip_map(&trip);
            if let Some(fields) = snapshot.as_object_mut() {
                fields.remove("internalNotes");
            }
            Response::from_json(
                &json!({"ok":true,"trip":snapshot, "pilotExpiresAt":guest["pilotExpiresAt"],
                                         "observedAt":guest["observedAt"]}),
            )
        }
        "itinerary" => {
            let items = hotels
                .prepare(crate::booking_checkout_http::ITINERARY)
                .bind(&[s(id)])?
                .all()
                .await?
                .results::<Value>()?;
            Response::from_json(&json!({"ok":true,"bookingID":id,"timezone":"Asia/Riyadh",
                                         "managed":!items.is_empty(),"items":items}))
        }
        "chat" => crate::client_care_http::dispatch(req, &env).await,
        _ => fail(404, "NOT_FOUND"),
    }
}
