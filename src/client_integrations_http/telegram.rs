pub(super) mod assets;
mod care_classify;
mod concierge;
pub(super) mod consent;
pub(super) mod mini;
mod storefront;
// Compatible with the existing webhook. No webhook mutations or plaintext credentials in D1.
mod bot;
mod notices;
use super::*;
use crate::{
    active_sale_crypto::gcm,
    active_sale_pdf::{decode, encode},
};
pub(super) use bot::webhook;
use hmac::{Hmac, Mac};
pub(super) use notices::tick;
use sha2::{Digest, Sha256};
use worker::{Fetch, RequestInit, RequestRedirect};
// Only trust the operator-configured host, never a forwarded request header.
// Local fixtures never send bot requests.
fn public_url(env: &Env, path: &str) -> String {
    let host = env.var("KEPLER_CLIENT_HOST").map(|v| v.to_string())
        .unwrap_or_else(|_| "iumrah-backend.helloiumrah.workers.dev".to_owned());
    format!("https://{host}{path}")
}

fn random<const N: usize>() -> Option<[u8; N]> {
    let a = js_sys::Uint8Array::new_with_length(N as u32);
    use wasm_bindgen::JsCast;
    let c = js_sys::Reflect::get(&js_sys::global(), &s("crypto")).ok()?;
    let f = js_sys::Reflect::get(&c, &s("getRandomValues"))
        .ok()?
        .dyn_into::<js_sys::Function>()
        .ok()?;
    f.call1(&c, &a).ok()?;
    a.to_vec().try_into().ok()
}
fn encode_url(b: &[u8]) -> String {
    encode(b)
        .trim_end_matches('=')
        .replace('+', "-")
        .replace('/', "_")
}
fn decode_url(b: &str) -> Option<Vec<u8>> {
    if b.len() > 1024
        || !b
            .bytes()
            .all(|v| v.is_ascii_alphanumeric() || v == b'-' || v == b'_')
    {
        return None;
    }
    decode(
        &(b.replace('-', "+").replace('_', "/") + &"=".repeat((4 - b.len() % 4) % 4)),
        768,
    )
}
fn purpose(env: &Env, context: &str) -> Option<String> {
    let secret = env.secret("IUMRAH_SESSION_SECRET").ok()?.to_string();
    if secret.trim().len() < 32 {
        return None;
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).ok()?;
    mac.update(b"iumrah:v25:telegram:");
    mac.update(context.as_bytes());
    Some(format!("{:x}", mac.finalize().into_bytes()))
}
fn key(env: &Env) -> Option<[u8; 32]> {
    Some(Sha256::digest(purpose(env, "mini-credentials")?.as_bytes()).into())
}
pub(super) async fn valid(store: &Storage<'_>, id: &str, c: &str) -> Result<bool> {
    let bookings = store.bookings()?;
    if let Some(session) = c.strip_prefix("a:") {
        if session.is_empty() || session.len() > 256 {
            return Ok(false);
        }
        let Some(user) = store
            .account(&sha256_hex(session), &quote::clock()?.1)
            .await?
        else {
            return Ok(false);
        };
        return Ok(store
            .hotels()?
            .prepare(crate::hotel_trip_http::OWN_TRIP)
            .bind(&[s(id), JsValue::from_f64(user.id as f64)])?
            .first::<Value>(None)
            .await?
            .is_some()
            && bookings
                .prepare("SELECT id FROM bookings WHERE id=?")
                .bind(&[s(id)])?
                .first::<Value>(None)
                .await?
                .is_some());
    }
    let token = c.strip_prefix("b:").unwrap_or(c);
    Ok((24..=128).contains(&token.len())
        && crate::booking_recovery_http::read(
            &bookings,
            "SELECT id FROM bookings WHERE id=? AND access_token_hash=?",
            id,
            &sha256_hex(token),
        )
        .await?
        .is_some())
}
pub(super) fn bot_token(env: &Env, local: bool) -> Option<String> {
    let token = env
        .secret("IUMRAH_TELEGRAM_BOT_TOKEN")
        .ok()?
        .to_string()
        .trim()
        .to_owned();
    if local {
        return (token == "local-test-only").then_some(token);
    }
    let (id, value) = token.split_once(':')?;
    if !(1..=20).contains(&id.len())
        || !id.bytes().all(|b| b.is_ascii_digit())
        || !(25..=180).contains(&value.len())
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return None;
    }
    Some(token)
}

// Endpoints are compile-time constants. Never log the URL, recipient or payload.
async fn api(token: &str, method: &'static str, data: Value) -> std::result::Result<Value, u16> {
    if token == "local-test-only" {
        return Ok(json!(true));
    }
    let headers = worker::Headers::new();
    headers
        .set("content-type", "application/json")
        .map_err(|_| 0u16)?;
    let mut init = RequestInit::new();
    init.with_method(Method::Post)
        .with_redirect(RequestRedirect::Manual)
        .with_headers(headers)
        .with_body(Some(s(&data.to_string())));
    let req = Request::new_with_init(
        &format!("https://api.telegram.org/bot{token}/{method}"),
        &init,
    )
    .map_err(|_| 0u16)?;
    let ctrl = worker::AbortController::default();
    let signal = ctrl.signal();
    let send = Box::pin(async move {
        let mut r = Fetch::Request(req)
            .send_with_signal(&signal)
            .await
            .map_err(|_| 0u16)?;
        if r.status_code() != 200 {
            return Err(r.status_code());
        }
        let mut v = r.json::<Value>().await.map_err(|_| 0u16)?;
        if v["ok"] == true {
            Ok(v["result"].take())
        } else {
            Err(0u16)
        }
    });
    let wait = Box::pin(worker::Delay::from(std::time::Duration::from_millis(6500)));
    match futures_util::future::select(send, wait).await {
        futures_util::future::Either::Left((r, _)) => r,
        futures_util::future::Either::Right((_, pending)) => {
            ctrl.abort();
            drop(pending);
            Err(0)
        }
    }
}
async fn username(env: &Env, token: &str, local: bool) -> Option<String> {
    if local {
        return (token == "local-test-only").then(|| "TestIumrahBot".into());
    }
    if !token
        .bytes()
        .all(|v| v.is_ascii_alphanumeric() || matches!(v, b':' | b'-' | b'_'))
    {
        return None;
    }
    let me = api(token, "getMe", json!({})).await.ok()?;
    let name = me["username"].as_str()?;
    if me["is_bot"] != true
        || !(5..=32).contains(&name.len())
        || !name.bytes().all(|v| v.is_ascii_alphanumeric() || v == b'_')
    {
        return None;
    }
    let hook = api(token, "getWebhookInfo", json!({})).await.ok()?;
    (hook["url"] == public_url(env, WEBHOOK)).then(|| name.to_owned())
}
fn locale(lang: &str) -> &'static str {
    let l = lang.trim().to_lowercase();
    if l.starts_with("en") {
        "en"
    } else if l.contains("cyr") || l.contains("кирил") || l.contains("kiril") {
        "uz_cyrl"
    } else if l.starts_with("uz") {
        "uz"
    } else {
        "ru"
    }
}
async fn open(k: &[u8], v: &Value) -> Option<String> {
    let iv = decode_url(field(v, "iv"))?;
    let bytes = decode_url(field(v, "ciphertext"))?;
    String::from_utf8(gcm(k, "", &iv, &bytes, false).await?).ok()
}
pub(super) async fn handle(
    env: &Env,
    store: &Storage<'_>,
    id: &str,
    post: bool,
    credential: &str,
    lang: &str,
    local: bool,
) -> Result<Response> {
    let db = store.bookings()?;
    let bot = bot_token(env, local);
    let k = key(env);
    if !post {
        let row=db.prepare("SELECT telegram_name,disabled_at FROM booking_telegram_subscriptions WHERE booking_id=?").bind(&[s(id)])?.first::<Value>(None).await?;
        let connected = row.as_ref().is_some_and(|r| r["disabled_at"].is_null());
        let mut ready = false;
        if connected && bot.is_some() {
            if let Some(k) = k {
                if let Some(v)=db.prepare("SELECT booking_token_ciphertext AS ciphertext,booking_token_iv AS iv FROM telegram_mini_active WHERE booking_id=?").bind(&[s(id)])?.first::<Value>(None).await?{
 if let Some(c)=open(&k,&v).await{ready=valid(store,id,&c).await?}
 }
            }
        }
        return Response::from_json(
            &json!({"ok":true,"linked":connected&&ready,"connected":connected,"miniAppReady":ready,"username":row.as_ref().map(|r|field(r,"telegram_name")).unwrap_or("")}),
        );
    }
    let (Some(bot), Some(k)) = (bot, k) else {
        return fail(503, "TELEGRAM_BOT_NOT_CONFIGURED");
    };
    let Some(name) = username(env, &bot, local).await else {
        return fail(502, "TELEGRAM_LINK_FAILED");
    };
    let (Some(raw), Some(iv)) = (random::<32>(), random::<12>()) else {
        return fail(503, "ENTROPY_UNAVAILABLE");
    };
    let token = raw.iter().map(|v| format!("{v:02x}")).collect::<String>();
    let hash = sha256_hex(&token);
    let Some(enc) = gcm(&k, "", &iv, credential.as_bytes(), true).await else {
        return fail(503, "TELEGRAM_SECURITY_NOT_CONFIGURED");
    };
    let (t, now) = quote::clock()?;
    let exp =
        (t + chrono::Duration::minutes(10)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    db.batch(vec![
 db.prepare("UPDATE booking_telegram_links SET used_at=? WHERE booking_id=? AND used_at IS NULL").bind(&[s(&now),s(id)])?,
 db.prepare("INSERT INTO booking_telegram_links(token_hash,booking_id,created_at,expires_at) VALUES(?,?,?,?)").bind(&[s(&hash),s(id),s(&now),s(&exp)])?,
 db.prepare("DELETE FROM telegram_mini_pending WHERE booking_id=? OR expires_at<=?").bind(&[s(id),s(&now)])?,
 db.prepare("INSERT INTO telegram_mini_pending(token_hash,booking_id,ciphertext,iv,language,expires_at) VALUES(?,?,?,?,?,?)").bind(&[s(&hash),s(id),s(&encode_url(&enc)),s(&encode_url(&iv)),s(locale(lang)),s(&exp)])?
 ]).await?;
    let mut r = Response::from_json(
        &json!({"ok":true,"booking":{"bookingID":id},"startParameter":token,"linkUrl":format!("https://t.me/{name}?start={token}"),"expiresAt":exp}),
    )?;
    r.headers_mut().set("cache-control", "no-store")?;
    Ok(r)
}

/// Fetch only public identity keys or a bounded classification response.
async fn external_json(req: Request, seconds: u64) -> Option<Value> {
    use futures_util::future::{select, Either};
    let controller = worker::AbortController::default();
    let signal = controller.signal();
    let work = Box::pin(async {
        let mut r = Fetch::Request(req).send_with_signal(&signal).await.ok()?;
        if r.status_code() != 200
            || r.headers()
                .get("content-length")
                .ok()?
                .and_then(|s| s.parse::<usize>().ok())
                .is_some_and(|v| v > 65536)
        {
            return None;
        }
        let bytes = r.bytes().await.ok()?;
        if bytes.len() > 65536 {
            return None;
        }
        serde_json::from_slice(&bytes).ok()
    });
    let outcome = match select(
        work,
        Box::pin(worker::Delay::from(std::time::Duration::from_secs(seconds))),
    )
    .await
    {
        Either::Left((out, _)) => out,
        Either::Right((_, pending)) => {
            controller.abort();
            drop(pending);
            None
        }
    };
    outcome
}
