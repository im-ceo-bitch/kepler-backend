//! First-party telemetry and authenticated Telegram Mini App handoff.
mod telegram;
use crate::{
    client_booking_http::{fail, field, read_body, s},
    quote_gateway_http as quote,
    storage::Storage,
};
use kepler_identity::{bearer, sha256_hex};
use kepler_package::guest::uuid;
use serde_json::{json, Value};
use wasm_bindgen::JsValue;
use worker::{Env, Method, Request, Response, Result};
const WEBHOOK: &str = "/api/telegram/webhook";
const LINK: &str = "/api/telegram/link";
const EVENTS: &str = "/api/catalog/hotels/intelligence/events";
pub fn is_path(path: &str) -> bool {
    matches!(path, LINK | EVENTS | WEBHOOK)
        || telegram::consent::is_path(path)
        || telegram::mini::is_path(path)
        || telegram::assets::is_path(path)
}
pub async fn dispatch(mut req: Request, env: &Env) -> Result<Response> {
    if telegram::consent::is_path(&req.path()) {
        return telegram::consent::dispatch(req, env).await;
    }
    if telegram::assets::is_path(&req.path()) {
        return telegram::assets::serve(req, env).await;
    }
    if telegram::mini::is_path(&req.path()) {
        return telegram::mini::dispatch(req, env).await;
    }
    if req.path() == WEBHOOK {
        return telegram::webhook(req, env).await;
    }
    let post = req.method() == Method::Post;
    let analytics = req.path() == EVENTS;
    if !post && (analytics || req.method() != Method::Get) {
        let mut r = fail(405, "METHOD_NOT_ALLOWED")?;
        r.headers_mut()
            .set("allow", if analytics { "POST" } else { "GET, POST" })?;
        return Ok(r);
    }
    let body = if post {
        match read_body(&mut req, if analytics { 16384 } else { 2048 }).await? {
            Ok(v) => v,
            Err(r) => return Ok(r),
        }
    } else {
        Value::Null
    };
    if analytics {
        return events(env, &body).await;
    }
    let id = if post {
        body.get("bookingId")
            .and_then(Value::as_str)
            .unwrap_or_else(|| field(&body, "bookingID"))
            .to_owned()
    } else {
        req.url()?
            .query_pairs()
            .find(|(k, _)| k == "bookingId")
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default()
    };
    if !quote::valid_booking_id(&id) {
        return fail(400, "INVALID_BOOKING_ID");
    }
    let store = Storage::new(env);
    let db = store.hotels()?;
    let token = req.headers().get("x-booking-token")?.unwrap_or_default();
    let auth = req.headers().get("authorization")?.unwrap_or_default();
    let credential = if let Some(session) = bearer(&auth) {
        let account = format!("a:{session}");
        if telegram::valid(&store, &id, &account).await? {
            account
        } else {
            format!("b:{}", token.trim())
        }
    } else {
        format!("b:{}", token.trim())
    };
    if !credential.starts_with("a:") && !telegram::valid(&store, &id, &credential).await? {
        return fail(401, "BOOKING_AUTH_INVALID");
    }
    if db
        .prepare(crate::booking_identity::TOMBSTONE)
        .bind(&[s(&id)])?
        .first::<Value>(None)
        .await?
        .is_some()
    {
        return fail(404, "BOOKING_NOT_FOUND");
    }
    let local = matches!(
        req.url()?.host_str(),
        Some("localhost" | "127.0.0.1" | "[::1]")
    ) && env
        .var("KEPLER_IOS_FIXTURE_MODE")
        .is_ok_and(|v| v.to_string() == "local-fixtures-v1");
    telegram::handle(
        env,
        &store,
        &id,
        post,
        &credential,
        field(&body, "language"),
        local,
    )
    .await
}
fn code(x: &str) -> bool {
    x.len() <= 64
        && x.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}
async fn events(env: &Env, b: &Value) -> Result<Response> {
    let visitor = field(b, "visitorId");
    let session = field(b, "sessionId");
    let app = field(b, "appVersion");
    if b["platform"] != "ios" || !uuid(visitor) || !uuid(session) || !code(app) {
        return fail(400, "INVALID_BATCH");
    }
    let Some(items) = b["events"]
        .as_array()
        .filter(|a| (1..=20).contains(&a.len()))
    else {
        return fail(400, "INVALID_BATCH");
    };
    let (now, stamp) = quote::clock()?;
    let db = env.d1("HOTELS_DB")?;
    let mut statements = Vec::with_capacity(items.len());
    for ev in items {
        let id = field(ev, "id");
        let name = field(ev, "name");
        let screen = field(ev, "screen");
        let element = field(ev, "elementId");
        if !uuid(id)
            || !matches!(
                name,
                "app_open"
                    | "app_first_open"
                    | "app_background"
                    | "screen_view"
                    | "screen_exit"
                    | "onboarding_completed"
            )
            || !code(screen)
            || !code(element)
            || screen.starts_with("IUM-")
            || element.starts_with("IUM-")
        {
            return fail(400, "INVALID_EVENT");
        }
        let Ok(t) = chrono::DateTime::parse_from_rfc3339(field(ev, "occurredAt")) else {
            return fail(400, "INVALID_EVENT_TIME");
        };
        if !(-300..=604800).contains(&(now - t.to_utc()).num_seconds()) {
            return fail(400, "INVALID_EVENT_TIME");
        }
        let duration = if ev["durationMs"].is_null() {
            JsValue::NULL
        } else if let Some(d) = ev["durationMs"].as_u64().filter(|d| *d <= 3600000) {
            JsValue::from_f64(d as f64)
        } else {
            return fail(400, "INVALID_EVENT_DURATION");
        };
        statements.push(db.prepare("INSERT INTO intelligence_events(event_id,visitor_id,session_id,event_name,screen,element_id,platform,app_version,occurred_at,duration_ms,created_at)
      VALUES(?1,?2,?3,?4,?5,?6,'ios',?7,?8,?9,?10) ON CONFLICT(event_id) DO NOTHING")
      .bind(&[s(id),s(visitor),s(session),s(name),s(screen),s(element),s(app),s(&t.to_utc().to_rfc3339_opts(chrono::SecondsFormat::Millis,true)),duration,s(&stamp)])?);
    }
    db.batch(statements).await?;
    Ok(Response::from_json(&json!({"ok":true}))?.with_status(202))
}

/// Schedule every five minutes in the consumer runtime only.
pub async fn tick(env: &Env) -> Result<()> {
    telegram::tick(env).await
}
