//! Separate authorization domains for family observation and trip companions.
//! Both reuse the same installation and account lifecycle. Room membership
//! confers no observational rights, access to booking details or contacts.
use crate::client_booking_http::{fail, field, s};
use kepler_identity::{
    bearer,
    contact::{normalize_email, normalize_phone},
    random_hex_32, random_otp, secret_eq, sha256_hex,
};
use serde_json::{json, Value};
use wasm_bindgen::JsValue;
use worker::{D1Database, D1PreparedStatement, Env, Error, Request, Response, Result};

pub(crate) mod care;
mod locator;
mod mutations;
mod places;
mod policy;
mod presentation;
mod projection;
mod together;
use presentation::{item, listing, lookup, trip};

pub const API: &str = "/api/package/family/invitations";
const DAY: i64 = 86_400_000;
const PAGE: &str = "/family/invite";
const BAD: &str = "INVALID_REQUEST";
fn n(v: i64) -> JsValue {
    JsValue::from_f64(v as f64)
}
fn error() -> Error {
    Error::RustError("family service unavailable".into())
}
fn id() -> Result<String> {
    random_hex_32().ok_or_else(error)
}
fn digest(kind: &str, value: &str) -> String {
    sha256_hex(&format!("iumrah.family.v2.{kind}:{value}"))
}
fn code(v: &str) -> bool {
    v.len() == 64
        && v.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn text(v: &Value, key: &str) -> String {
    field(v, key).to_owned()
}
fn integer(v: &Value, key: &str) -> i64 {
    v[key]
        .as_i64()
        .or_else(|| v[key].as_f64().map(|x| x as i64))
        .unwrap_or(0)
}
fn nullable(v: Option<&str>) -> JsValue {
    v.map(s).unwrap_or(JsValue::NULL)
}
fn success() -> Result<Response> {
    Response::from_json(&json!({"ok":true}))
}
fn stmt(db: &D1Database, sql: &str, args: &[JsValue]) -> Result<D1PreparedStatement> {
    db.prepare(sql).bind(args)
}
async fn one(db: &D1Database, sql: &str, args: &[JsValue]) -> Result<Option<Value>> {
    stmt(db, sql, args)?.first::<Value>(None).await
}
async fn rows(db: &D1Database, sql: &str, args: &[JsValue]) -> Result<Vec<Value>> {
    stmt(db, sql, args)?.all().await?.results::<Value>()
}
struct Context {
    db: D1Database,
    bookings: D1Database,
    now: i64,
    account: i64,
    device: String,
    account_hash: String,
    // Empty for a first-time viewer without an existing family record.
    observer: String,
}
// Scheduled retention complements request-time cleanup. Reads independently
// enforce expiry, even when the scheduled job is delayed or disabled.
pub async fn expire(env: &Env) -> Result<()> {
    let db = env.d1("HOTELS_DB")?;
    let now = js_sys::Date::now() as i64;
    let (retention, delivery) = futures_util::join!(
        mutations::sweep(&db, now),
        together::push::scheduled(env, &db, now)
    );
    retention.and(delivery)
}

pub fn handles(path: &str) -> bool {
    path == API || path == PAGE || path.strip_prefix("/family/invite/").is_some_and(code)
}
pub async fn dispatch(req: Request, env: &Env, execution: &worker::Context) -> Result<Response> {
    if !crate::client_runtime::identity(env) {
        return fail(503, "FAMILY_UNAVAILABLE");
    }
    let mut r = match inner(req, env, execution).await {
        Ok(x) => x,
        Err(_) => fail(503, "FAMILY_UNAVAILABLE")?,
    };
    let h = r.headers_mut();
    h.set("cache-control", "private, no-store")?;
    h.set("referrer-policy", "no-referrer")?;
    h.set("x-content-type-options", "nosniff")?;
    h.set("x-robots-tag", "noindex, nofollow, noarchive")?;
    Ok(r)
}
async fn inner(mut req: Request, env: &Env, execution: &worker::Context) -> Result<Response> {
    let path = req.path();
    if path != API {
        return presentation::landing(&req);
    }
    if req.method().to_string() != "POST" {
        return fail(405, "METHOD_NOT_ALLOWED");
    }
    let content = req.headers().get("content-type")?.unwrap_or_default();
    if !content
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .eq_ignore_ascii_case("application/json")
        || req.url()?.query().is_some()
    {
        return fail(400, BAD);
    }
    if req
        .headers()
        .get("content-length")?
        .is_some_and(|x| x.parse::<usize>().unwrap_or(usize::MAX) > 16384)
    {
        return fail(413, BAD);
    }
    let bytes = req.bytes().await?;
    if bytes.len() > 16384 {
        return fail(413, BAD);
    }
    let Ok(body) = serde_json::from_slice::<Value>(&bytes) else {
        return fail(400, BAD);
    };
    let action = field(&body, "action");
    // Only a proximity handshake may need more than the original 4 KiB.
    if bytes.len() > 4096
        && !(action == "together" && matches!(field(&body, "op"), "peer" | "endPeer" | "askNearby"))
    {
        return fail(413, BAD);
    }
    if !matches!(
        action,
        "together"
            | "list"
            | "preview"
            | "accept"
            | "decline"
            | "issue"
            | "upgrade"
            | "confirm"
            | "revoke"
            | "leave"
            | "update"
            | "position"
            | "startLocation"
            | "stopLocation"
            | "ask"
            | "acknowledge"
            | "signal"
            | "care"
            | "events"
            | "notifications"
            | "template"
            | "history"
    ) {
        return fail(400, BAD);
    }
    let db = env.d1("HOTELS_DB")?;
    let now = js_sys::Date::now() as i64;
    let iso = js_sys::Date::new_0()
        .to_iso_string()
        .as_string()
        .ok_or_else(error)?;
    let mut account_hash = String::new();
    let account = if let Some(header) = req.headers().get("authorization")? {
        let Some(token) = bearer(&header) else {
            return fail(401, "ACCOUNT_REQUIRED");
        };
        account_hash = sha256_hex(token);
        let Some(user) = crate::storage::Storage::new(env)
            .account(&account_hash, &iso)
            .await?
        else {
            return fail(401, "ACCOUNT_REQUIRED");
        };
        user.id as i64
    } else {
        0
    };
    let raw = req.headers().get("x-family-session")?.unwrap_or_default();
    if !raw.is_empty() && !code(&raw) {
        return fail(401, "SESSION_INVALID");
    }
    let device = if raw.is_empty() {
        String::new()
    } else {
        digest("session", &raw)
    };
    if action == "upgrade" && (account == 0 || device.is_empty()) {
        return fail(401, "ACCOUNT_REQUIRED");
    }
    let ip = req.headers().get("cf-connecting-ip")?.unwrap_or_default();
    let bucket = match action {
        "together" => match field(&body, "op") {
            "list" | "peer" | "status" | "resolve" => "together-read",
            "push" if body["enabled"].as_bool() == Some(false) => "together-stop",
            "issue" => "issue",
            "stop" | "endPeer" | "leave" | "remove" => "together-stop",
            _ => "together-write",
        },
        "list" | "history" => "read",
        // A busy multi-recipient publisher must always be able to stop.
        "issue" | "position" | "startLocation" | "stopLocation" => action,
        _ => "write",
    };
    let key = digest(
        "quota",
        &format!(
            "{bucket}:{account}:{}",
            if action == "together"
                && account == 0
                && !device.is_empty()
                && matches!(bucket, "together-read" | "together-stop")
            {
                &device
            } else if account == 0 {
                ip.as_str()
            } else {
                ""
            }
        ),
    );
    let rate=one(&db,"INSERT INTO family_limits_v2(subject,until_ms,attempts) VALUES(?1,?2+60000,1)
        ON CONFLICT(subject) DO UPDATE SET attempts=CASE WHEN until_ms<=?2 THEN 1 ELSE attempts+1 END,
        until_ms=CASE WHEN until_ms<=?2 THEN ?2+60000 ELSE until_ms END RETURNING attempts",&[s(&key),n(now)]).await?.ok_or_else(error)?;
    let attempts = integer(&rate, "attempts");
    if attempts
        > match bucket {
            "issue" => 15,
            "read" | "together-read" | "together-stop" => 240,
            "together-write" => 120,
            "position" | "startLocation" | "stopLocation" if account > 0 => 300,
            _ => 60,
        }
    {
        return fail(429, "RATE_LIMITED");
    }
    if attempts == 1 {
        mutations::sweep(&db, now).await?;
    }
    let observer = if account > 0 {
        one(
            &db,
            "SELECT id FROM family_observers_v2 WHERE account_id=?1",
            &[n(account)],
        )
        .await?
        .map(|r| text(&r, "id"))
        .unwrap_or_default()
    } else if !device.is_empty() {
        let session=one(&db,"UPDATE family_devices_v2 SET expires_ms=?2 WHERE token_hash=?1 AND upgraded_ms IS NULL AND expires_ms>?3
          AND EXISTS(SELECT 1 FROM family_observers_v2 o WHERE o.id=family_devices_v2.observer_id AND o.account_id IS NULL)
          RETURNING observer_id",&[s(&device),n(now+30*DAY),n(now)]).await?;
        if session.is_none() && action == "list" {
            return fail(401, "SESSION_INVALID");
        }
        session.map(|r| text(&r, "observer_id")).unwrap_or_default()
    } else {
        String::new()
    };
    let ctx = Context {
        db,
        bookings: env.d1("BOOKINGS_DB")?,
        now,
        account,
        device,
        account_hash,
        observer,
    };
    if matches!(action, "issue" | "accept") && body["adult"].as_bool() != Some(true) {
        return fail(403, "AGE_REQUIRED");
    }
    match action {
        "together" => {
            let result = together::dispatch(&ctx, &body).await;
            if result.as_ref().is_ok_and(|r| r.status_code() == 200)
                && (field(&body, "op") != "list" || attempts == 1)
            {
                together::push::wake(env, execution, &body, &ctx.observer);
            }
            result
        }
        "list" => listing(&ctx).await,
        "ask" | "acknowledge" | "startLocation" | "stopLocation" => {
            locator::dispatch(&ctx, &body).await
        }
        "care" => care::submit(&ctx, &body).await,
        "issue" => mutations::issue(&ctx, &body).await,
        "upgrade" => mutations::upgrade(&ctx).await,
        "preview" | "accept" | "decline" => mutations::redeem(&ctx, &body).await,
        "events" | "notifications" | "template" | "history" => policy::extra(&ctx, &body).await,
        _ => mutations::manage(&ctx, &body).await,
    }
}
