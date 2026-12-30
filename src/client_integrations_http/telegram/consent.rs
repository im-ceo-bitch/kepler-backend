//! Telegram web login uses a one-time browser nonce, then a one-time booking ticket.
//! Ownership, ticket use, revocation and notification enqueue share a D1 batch.
use super::*;
use chrono::{Duration, SecondsFormat};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

const CHALLENGE: &str = "/api/telegram/consent/challenge";
const VERIFY: &str = "/api/telegram/consent/verify";
const ATTACH: &str = "/api/telegram/consent/attach";
const NONCES:&str="CREATE TABLE IF NOT EXISTS telegram_login_nonces (digest TEXT PRIMARY KEY,expires_at TEXT NOT NULL)";
const TICKETS:&str="CREATE TABLE IF NOT EXISTS telegram_booking_consents (ticket_hash TEXT PRIMARY KEY,telegram_id TEXT NOT NULL,telegram_name TEXT NOT NULL DEFAULT '',created_at TEXT NOT NULL,expires_at TEXT NOT NULL,used_at TEXT)";
const ISSUE:&str="INSERT INTO telegram_booking_consents(ticket_hash,telegram_id,telegram_name,created_at,expires_at)
 SELECT ?1,?2,?3,?4,?5 FROM telegram_login_nonces WHERE digest=?6 AND expires_at>?4 RETURNING ticket_hash";
const WEB_CLAIM:&str="INSERT INTO booking_telegram_subscriptions(booking_id,telegram_id,telegram_name,connected_at)
 SELECT b.id,c.telegram_id,c.telegram_name,?3 FROM bookings b CROSS JOIN telegram_booking_consents c
 WHERE b.id=?1 AND b.access_token_hash=?2 AND c.ticket_hash=?4 AND c.expires_at>?3 AND c.used_at IS NULL
 ON CONFLICT(booking_id) DO UPDATE SET telegram_id=excluded.telegram_id,telegram_name=excluded.telegram_name,
 connected_at=excluded.connected_at,disabled_at=NULL RETURNING telegram_id";
pub(crate) fn is_path(path: &str) -> bool {
    matches!(path, CHALLENGE | VERIFY | ATTACH)
}
fn hex(v: &str) -> bool {
    v.len() == 64 && v.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f'))
}
fn secret() -> Result<String> {
    random::<32>()
        .map(|v| format!("{:x}", Sha256::digest(v)))
        .ok_or_else(|| worker::Error::RustError("entropy unavailable".into()))
}
fn cookie(req: &Request) -> Result<String> {
    let value = req.headers().get("cookie")?.unwrap_or_default();
    Ok(value
        .split(';')
        .filter_map(|v| v.trim().strip_prefix("iumrah_tg_nonce="))
        .find(|n| hex(n))
        .unwrap_or("")
        .to_owned())
}
fn reply(body: Value, nonce: &str) -> Result<Response> {
    let mut r = Response::from_json(&body)?;
    r.headers_mut().set("cache-control", "no-store")?;
    r.headers_mut().set("set-cookie",&format!("iumrah_tg_nonce={nonce}; Path=/api/telegram/consent; HttpOnly; Secure; SameSite=Lax; Max-Age={}",if nonce.is_empty(){0}else{600}))?;
    Ok(r)
}
async fn webcrypto(subtle: &JsValue, name: &str, args: &[JsValue]) -> Option<JsValue> {
    let f = js_sys::Reflect::get(subtle, &s(name))
        .ok()?
        .dyn_into::<js_sys::Function>()
        .ok()?;
    let a = js_sys::Array::new();
    for item in args {
        a.push(item);
    }
    let p = f
        .apply(subtle, &a)
        .ok()?
        .dyn_into::<js_sys::Promise>()
        .ok()?;
    JsFuture::from(p).await.ok()
}
fn claims(v: &str) -> Option<Value> {
    if !v
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return None;
    }
    let part = v.replace('-', "+").replace('_', "/") + &"=".repeat((4 - v.len() % 4) % 4);
    serde_json::from_slice(&decode(&part, 8192)?).ok()
}
async fn identity(token: &str, nonce: &str, client: &str, now: i64) -> Option<(String, String)> {
    let (signed, sig) = token.rsplit_once('.')?;
    let (hdr, body) = signed.split_once('.')?;
    let header = claims(hdr)?;
    let kid = field(&header, "kid");
    if header["alg"] != "RS256" || kid.is_empty() || kid.len() > 180 || header.get("crit").is_some()
    {
        return None;
    }
    let data = claims(body)?;
    let aud = &data["aud"];
    if data["iss"] != "https://oauth.telegram.org"
        || data["nonce"] != nonce
        || field(&data, "sub").is_empty()
        || !(aud == client
            || aud
                .as_array()
                .is_some_and(|a| a.iter().any(|x| x == client)))
        || data["exp"].as_i64()? <= now
        || !(now - 900..=now + 60).contains(&data["iat"].as_i64()?)
        || data
            .get("nbf")
            .is_some_and(|v| v.as_i64().is_none_or(|n| n > now + 30))
    {
        return None;
    }
    let id = match &data["id"] {
        Value::Number(n) => n.as_u64()?.to_string(),
        Value::String(t) => t.clone(),
        Value::Null => field(&data, "sub").to_owned(),
        _ => return None,
    };
    if !id
        .parse::<u64>()
        .ok()
        .is_some_and(|n| n > 0 && n.to_string() == id)
    {
        return None;
    }
    let sig = decode_url(sig)?;
    let mut init = RequestInit::new();
    init.with_method(Method::Get)
        .with_redirect(RequestRedirect::Error);
    let req =
        Request::new_with_init("https://oauth.telegram.org/.well-known/jwks.json", &init).ok()?;
    let keys = external_json(req, 5).await?;
    let jwk = keys["keys"].as_array()?.iter().find(|k| {
        k["kid"] == kid
            && k["kty"] == "RSA"
            && (k["alg"].is_null() || k["alg"] == "RS256")
            && (k["use"].is_null() || k["use"] == "sig")
    })?;
    let crypto = js_sys::Reflect::get(&js_sys::global(), &s("crypto")).ok()?;
    let subtle = js_sys::Reflect::get(&crypto, &s("subtle")).ok()?;
    let key = js_sys::JSON::parse(&jwk.to_string()).ok()?;
    let algo = js_sys::JSON::parse(r#"{"name":"RSASSA-PKCS1-v1_5","hash":"SHA-256"}"#).ok()?;
    let usages = js_sys::Array::new();
    usages.push(&s("verify"));
    let key = webcrypto(
        &subtle,
        "importKey",
        &[s("jwk"), key, algo, JsValue::FALSE, usages.into()],
    )
    .await?;
    let sig = js_sys::Uint8Array::from(sig.as_slice());
    let msg = js_sys::Uint8Array::from(signed.as_bytes());
    if webcrypto(
        &subtle,
        "verify",
        &[s("RSASSA-PKCS1-v1_5"), key, sig.into(), msg.into()],
    )
    .await?
    .as_bool()
        != Some(true)
    {
        return None;
    }
    Some((
        id,
        field(&data, "preferred_username")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .take(64)
            .collect(),
    ))
}

pub(crate) async fn dispatch(mut req: Request, env: &Env) -> Result<Response> {
    let path = req.path();
    if !matches!(
        (path.as_str(), req.method()),
        (CHALLENGE, Method::Get)
            | (VERIFY, Method::Post)
            | (ATTACH, Method::Get | Method::Post | Method::Delete)
    ) {
        return fail(405, "METHOD_NOT_ALLOWED");
    }
    let body = if req.method() == Method::Post {
        match read_body(&mut req, 10000).await? {
            Ok(v) => v,
            Err(r) => return Ok(r),
        }
    } else {
        Value::Null
    };
    if path == ATTACH {
        return attach(&req, env, &body).await;
    }
    let client = crate::staff_login_http::setting(env, "TELEGRAM_LOGIN_CLIENT_ID");
    if !(4..=20).contains(&client.len())
        || !client.bytes().all(|b| b.is_ascii_digit())
        || bot_token(env, false).is_none()
    {
        return if path == CHALLENGE {
            Response::from_json(&json!({"enabled":false}))
        } else {
            fail(503, "TELEGRAM_NOT_CONFIGURED")
        };
    }
    let db = env.d1("BOOKINGS_DB")?;
    let (t, now) = quote::clock()?;
    let expiry = |n| (t + Duration::minutes(n)).to_rfc3339_opts(SecondsFormat::Millis, true);
    let nonce = cookie(&req)?;
    db.prepare(NONCES).run().await?;
    let digest = sha256_hex(&nonce);
    let active = !nonce.is_empty()
        && db
            .prepare("SELECT digest FROM telegram_login_nonces WHERE digest=? AND expires_at>?")
            .bind(&[s(&digest), s(&now)])?
            .first::<Value>(None)
            .await?
            .is_some();
    if path == CHALLENGE {
        let nonce = if active { nonce } else { secret()? };
        db.batch(vec![
            db.prepare("DELETE FROM telegram_login_nonces WHERE expires_at<=?")
                .bind(&[s(&now)])?,
            db.prepare(
                "INSERT OR IGNORE INTO telegram_login_nonces(digest,expires_at) VALUES(?,?)",
            )
            .bind(&[s(&sha256_hex(&nonce)), s(&expiry(10))])?,
        ])
        .await?;
        return reply(
            json!({"enabled":true,"nonce":nonce,"clientId":client}),
            &nonce,
        );
    }
    if !active {
        return fail(400, "TELEGRAM_AUTH_EXPIRED");
    }
    let token = field(&body, "idToken");
    if token.is_empty() || token.len() > 8192 {
        return fail(400, "TELEGRAM_AUTH_INVALID");
    }
    let Some((user, username)) = identity(token, &nonce, &client, t.timestamp()).await else {
        return fail(401, "TELEGRAM_AUTH_FAILED");
    };
    let ticket = secret()?;
    let r = db
        .batch(vec![
            db.prepare(TICKETS),
            db.prepare(ISSUE).bind(&[
                s(&sha256_hex(&ticket)),
                s(&user),
                s(&username),
                s(&quote::clock()?.1),
                s(&expiry(15)),
                s(&digest),
            ])?,
            db.prepare("DELETE FROM telegram_login_nonces WHERE digest=?")
                .bind(&[s(&digest)])?,
        ])
        .await?;
    if r[1].results::<Value>()?.is_empty() {
        return fail(400, "TELEGRAM_AUTH_EXPIRED");
    }
    reply(json!({"ok":true,"ticket":ticket,"username":username}), "")
}

async fn attach(req: &Request, env: &Env, b: &Value) -> Result<Response> {
    let id = if req.method() == Method::Post {
        field(b, "bookingId").to_owned()
    } else {
        req.url()?
            .query_pairs()
            .find(|p| p.0 == "bookingId")
            .map(|p| p.1.into_owned())
            .unwrap_or_default()
    };
    let token = req.headers().get("x-booking-token")?.unwrap_or_default();
    let token = token.trim();
    if !quote::valid_booking_id(&id) || !(24..=128).contains(&token.len()) {
        return fail(401, "BOOKING_ACCESS_REQUIRED");
    }
    let db = env.d1("BOOKINGS_DB")?;
    let hash = sha256_hex(token);
    let Some(state)=crate::booking_recovery_http::read(&db,"SELECT s.telegram_name,s.disabled_at FROM bookings b LEFT JOIN booking_telegram_subscriptions s ON b.id=s.booking_id WHERE b.id=? AND b.access_token_hash=?",&id,&hash).await? else{return fail(404,"BOOKING_NOT_FOUND")};
    if req.method() == Method::Get {
        return Response::from_json(
            &json!({"connected":!state["telegram_name"].is_null()&&state["disabled_at"].is_null(),"username":field(&state,"telegram_name")}),
        );
    }
    let now = quote::clock()?.1;
    let deleting = req.method() == Method::Delete;
    let ticket = field(b, "ticket");
    let mut batch = Vec::new();
    if deleting {
        batch.push(db.prepare("UPDATE booking_telegram_subscriptions SET disabled_at=?3 WHERE booking_id=?1 AND EXISTS(SELECT 1 FROM bookings WHERE id=?1 AND access_token_hash=?2)").bind(&[s(&id),s(&hash),s(&now)])?);
    } else {
        if !hex(ticket) {
            return fail(400, "TELEGRAM_CONSENT_EXPIRED");
        }
        db.prepare(TICKETS).run().await?;
        let digest = sha256_hex(ticket);
        batch.push(
            db.prepare(WEB_CLAIM)
                .bind(&[s(&id), s(&hash), s(&now), s(&digest)])?,
        );
    }
    // Every write is conditional on authorization and on the ticket still being unclaimed
    // at the time of this batch. A stale or replayed ticket cannot erase another subscription.
    let condition = if deleting {
        "EXISTS(SELECT 1 FROM bookings WHERE id=?1 AND access_token_hash=?2)"
    } else {
        "EXISTS(SELECT 1 FROM telegram_booking_consents WHERE ticket_hash=?2 AND expires_at>?3 AND used_at IS NULL)"
    };
    let mut cleanup = Vec::new();
    let digest = sha256_hex(ticket);
    for query in [
        "DELETE FROM booking_telegram_outbox WHERE booking_id=?1",
        "DELETE FROM telegram_mini_credentials WHERE booking_id=?1",
        "DELETE FROM telegram_mini_pending WHERE booking_id=?1",
        "UPDATE booking_telegram_links SET used_at=?3 WHERE booking_id=?1 AND used_at IS NULL",
    ] {
        let query = if deleting && query.contains("outbox") {
            "DELETE FROM booking_telegram_outbox WHERE booking_id=?1 AND delivered_at IS NULL"
        } else {
            query
        };
        let cond = if deleting {
            format!("{condition} AND ?3 IS NOT NULL")
        } else {
            format!("{condition} AND EXISTS(SELECT 1 FROM bookings WHERE id=?1 AND access_token_hash=?4)")
        };
        let mut args = vec![s(&id), s(if deleting { &hash } else { &digest }), s(&now)];
        if !deleting {
            args.push(s(&hash))
        }
        cleanup.push(db.prepare(&format!("{query} AND {cond}")).bind(&args)?);
    }
    let index = cleanup.len();
    cleanup.extend(batch);
    if !deleting {
        cleanup.push(db.prepare("INSERT INTO booking_telegram_outbox(booking_id,status,created_at) SELECT id,status,?3 FROM bookings WHERE id=?1 AND access_token_hash=?2 AND EXISTS(SELECT 1 FROM telegram_booking_consents WHERE ticket_hash=?4 AND expires_at>?3 AND used_at IS NULL)").bind(&[s(&id),s(&hash),s(&now),s(&digest)])?);
        cleanup.push(db.prepare("UPDATE telegram_booking_consents SET used_at=?3 WHERE ticket_hash=?4 AND used_at IS NULL AND expires_at>?3 AND EXISTS(SELECT 1 FROM bookings WHERE id=?1 AND access_token_hash=?2)").bind(&[s(&id),s(&hash),s(&now),s(&digest)])?);
    }
    let r = db.batch(cleanup).await?;
    if deleting {
        return Response::from_json(&json!({"ok":true}));
    }
    if r[index].results::<Value>()?.is_empty() {
        return fail(400, "TELEGRAM_CONSENT_EXPIRED");
    }
    if let Some(token) = bot_token(env, false) {
        let _ = notices::drain(env, &db, &token, &id).await;
    }
    let sent=db.prepare("SELECT 1 AS delivered FROM booking_telegram_outbox WHERE booking_id=? AND delivered_at IS NOT NULL LIMIT 1").bind(&[s(&id)])?.first::<Value>(None).await?.is_some();
    Response::from_json(&json!({"ok":true,"sent":sent}))
}
