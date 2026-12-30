//! Only an OTP session issues a short-lived pairing token. Telegram verifies the private chat.
use super::*;
use crate::{active_sale_http::output, business_http::fail, native_business_release as release};
use futures_util::StreamExt;
use hmac::{Hmac, Mac};
use kepler_identity::{bearer, random_token, secret_eq};
use serde_json::json;
use sha2::Sha256;
use worker::{Method, Request, Response};

const CLIENT: &str = "/api/business/v1/trip-access/notifications";
const TG: &str = "/api/business/v1/notifications/telegram";
const WA: &str = "/api/business/v1/notifications/whatsapp";
pub(crate) fn handles(path: &str) -> bool {
    matches!(path, CLIENT | TG | WA)
}
pub(crate) async fn serve(req: Request, env: &Env) -> Result<Response> {
    let mut r = match dispatch(req, env).await {
        Ok(r) => r,
        Err(_) => fail(503, "NOTIFICATIONS_UNAVAILABLE")?,
    };
    let h = r.headers_mut();
    h.set("cache-control", "private, no-store")?;
    h.set("x-content-type-options", "nosniff")?;
    h.set("referrer-policy", "no-referrer")?;
    Ok(r)
}
fn denied() -> Result<Response> {
    fail(403, "NOTIFICATIONS_DENIED")
}
fn bad() -> Result<Response> {
    fail(400, "INVALID_REQUEST")
}
fn ok() -> Result<Response> {
    output(json!({"ok":true}))
}
fn opaque(token: &str) -> bool {
    token.len() == 43
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}
fn meta_signature(env: &Env, sig: &str, body: &[u8]) -> bool {
    let Some(key) =
        delivery::secret(env, "KEPLER_CONNECT_WHATSAPP_APP_SECRET").filter(|x| x.len() >= 16)
    else {
        return false;
    };
    let Some(hex) = sig
        .strip_prefix("sha256=")
        .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
    else {
        return false;
    };
    let Ok(bytes) = (0..64)
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
        .collect::<std::result::Result<Vec<u8>, _>>()
    else {
        return false;
    };
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(key.as_bytes()) else {
        return false;
    };
    mac.update(body);
    mac.verify_slice(&bytes).is_ok()
}
async fn dispatch(mut req: Request, env: &Env) -> Result<Response> {
    if !release::active(env) {
        return fail(503, "NOTIFICATIONS_UNAVAILABLE");
    }
    let path = req.path();
    let url = req.url()?;
    if path == WA && req.method() == Method::Get {
        let Some(expected) =
            delivery::secret(env, "KEPLER_CONNECT_WHATSAPP_VERIFY").filter(|s| s.len() >= 16)
        else {
            return denied();
        };
        let field = |key: &str| {
            url.query_pairs()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default()
        };
        let challenge = field("hub.challenge");
        return if field("hub.mode") == "subscribe"
            && secret_eq(&field("hub.verify_token"), &expected)
            && (1..=128).contains(&challenge.len())
            && challenge.bytes().all(|b| b.is_ascii_digit())
        {
            Response::ok(challenge)
        } else {
            denied()
        };
    }
    if req.method() != Method::Post || url.query().is_some() {
        return bad();
    }
    let header = |key: &str| req.headers().get(key).ok().flatten().unwrap_or_default();
    if !header("content-type")
        .split(';')
        .next()
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"))
    {
        return fail(415, "JSON_REQUIRED");
    }
    let mut hash = String::new();
    if path == CLIENT {
        let origin = header("origin");
        if (!origin.is_empty()
            && origin != "https://iumrah.app"
            && !(release::local(env) && origin == url.origin().ascii_serialization()))
            || header("sec-fetch-site") == "cross-site"
        {
            return denied();
        }
        let auth = header("authorization");
        let Some(token) = bearer(&auth).filter(|v| opaque(v)) else {
            return fail(401, "VERIFICATION_REQUIRED");
        };
        hash = sha256_hex(token);
    } else if path == TG
        && !delivery::telegram_secret(env)
            .is_some_and(|v| secret_eq(&v, &header("x-telegram-bot-api-secret-token")))
    {
        return denied();
    }
    let sig = header("x-hub-signature-256");
    let max = if path == CLIENT { 512 } else { 65536 };
    let mut buf = Vec::new();
    let mut parts = req.stream()?;
    while let Some(chunk) = parts.next().await {
        let chunk = chunk?;
        if buf.len() + chunk.len() > max {
            return fail(413, "BODY_TOO_LARGE");
        }
        buf.extend(chunk);
    }
    if path == WA && !meta_signature(env, &sig, &buf) {
        return denied();
    }
    let Ok(body) = serde_json::from_slice::<Value>(&buf) else {
        return bad();
    };
    let db = env.d1("HOTELS_DB")?;
    match path.as_str() {
        CLIENT => client(&db, env, &hash, &body).await,
        TG => pair(&db, env, &body).await,
        WA => receipts(&db, env, &body).await,
        _ => bad(),
    }
}
async fn client(db: &D1Database, env: &Env, hash: &str, body: &Value) -> Result<Response> {
    if !body.as_object().is_some_and(|o| o.len() == 1) {
        return bad();
    }
    let Some(v)=query(db,"SELECT v.org,v.slot,l.slot AS linked_slot,l.paired,l.bot,l.valid_until>unixepoch() AS pending FROM kb_trip_verified v LEFT JOIN kb_telegram_link l
 ON l.org=v.org AND l.sale=v.sale AND l.invite=v.invite
 WHERE v.access_hash=?1",&[hash])?.first::<Value>(None).await? else{return fail(401,"VERIFICATION_REQUIRED")};
    let org = t(&v, "org");
    let own = v["linked_slot"].is_null() || v["linked_slot"] == v["slot"];
    let cfg = delivery::config(env, org).filter(|c| {
        delivery::available(env, c, "telegram")
            && (own || (v["paired"].is_null() && v["pending"] != 1))
            && (v["paired"].is_null() || v["bot"] == c["telegram_bot"])
    });
    let mut result = json!({"ok":true,"telegramReady":cfg.is_some(),"telegramPaired":own&&v["paired"].is_number()});
    match t(body, "action") {
        "status" => (),
        "disconnect" => {
            query(db,"DELETE FROM kb_telegram_link AS l WHERE EXISTS(SELECT 1 FROM kb_trip_verified v
    WHERE v.access_hash=?1 AND v.org=l.org AND v.sale=l.sale AND v.invite=l.invite AND v.slot=l.slot)",&[hash])?.run().await?;
            result["telegramPaired"] = json!(false);
        }
        "telegram" => {
            let Some(cfg) = cfg else {
                return fail(503, "TELEGRAM_UNAVAILABLE");
            };
            let bot = t(&cfg, "telegram_bot");
            let (Some(token), Some(id)) = (random_token(), crypto::uuid()) else {
                return fail(503, "TELEGRAM_UNAVAILABLE");
            };
            if query(
                db,
                include_str!("link.sql"),
                &[hash, &sha256_hex(&token), &id, bot, org],
            )?
            .first::<Value>(None)
            .await?
            .is_none()
            {
                return fail(409, "TELEGRAM_LINK_UNAVAILABLE");
            }
            result["telegramURL"] = json!(format!("https://t.me/{bot}?start={token}"));
        }
        _ => return bad(),
    }
    output(result)
}
async fn pair(db: &D1Database, env: &Env, body: &Value) -> Result<Response> {
    let m = &body["message"];
    let Some(chat) = m["chat"]["id"]
        .as_i64()
        .filter(|x| *x > 0 && *x < (1_i64 << 52))
    else {
        return ok();
    };
    if !m["forward_origin"].is_null()
        || !m["via_bot"].is_null()
        || m["is_automatic_forward"] == true
        || m["chat"]["type"] != "private"
        || m["from"]["is_bot"] != false
        || m["from"]["id"].as_i64() != Some(chat)
    {
        return ok();
    }
    let Some(token) = t(m, "text").strip_prefix("/start ").filter(|x| opaque(x)) else {
        return ok();
    };
    let hash = sha256_hex(token);
    let Some(v) = query(
        db,
        "SELECT l.org,l.sale AS id,l.binding,i.actor FROM kb_telegram_link l
 JOIN kb_connect_invite i ON i.org=l.org AND i.sale=l.sale AND i.id=l.invite
 WHERE l.token_hash=?1 AND l.valid_until>unixepoch()",
        &[&hash],
    )?
    .first::<Value>(None)
    .await?
    else {
        return ok();
    };
    let Some(cfg) =
        delivery::config(env, t(&v, "org")).filter(|c| delivery::available(env, c, "telegram"))
    else {
        return ok();
    };
    let binding = t(&v, "binding");
    let Some(cipher) = crypto::seal(
        env,
        &aad(&v, &format!("telegram:{binding}")),
        &chat.to_string(),
    )
    .await
    else {
        return fail(503, "VAULT_UNAVAILABLE");
    };
    query(
        db,
        include_str!("pair.sql"),
        &[&hash, binding, &cipher, t(&cfg, "telegram_bot")],
    )?
    .run()
    .await?;
    ok()
}

async fn receipts(db: &D1Database, env: &Env, body: &Value) -> Result<Response> {
    let Some(cfg) = delivery::settings(env) else {
        return denied();
    };
    let phone_id = t(&cfg, "whatsapp_phone_id");
    if body["object"] != "whatsapp_business_account" || phone_id.is_empty() {
        return bad();
    }
    let mut stmts = Vec::new();
    let orgs = cfg["orgs"].to_string();
    for entry in body["entry"].as_array().into_iter().flatten() {
        for change in entry["changes"].as_array().into_iter().flatten() {
            let value = &change["value"];
            if change["field"] != "messages" || value["metadata"]["phone_number_id"] != phone_id {
                continue;
            }
            for item in value["statuses"].as_array().into_iter().flatten() {
                let id = t(item, "id");
                let state = match t(item, "status") {
                    "delivered" | "read" => "delivered",
                    "failed" => "failed",
                    _ => continue,
                };
                if id.is_empty() || id.len() > 512 {
                    continue;
                }
                if stmts.len() >= 40 {
                    return fail(413, "BODY_TOO_LARGE");
                }
                stmts.push(query(db, include_str!("receipt.sql"), &[id, state, &orgs])?);
            }
        }
    }
    if !stmts.is_empty() {
        db.batch(stmts).await?;
    }
    ok()
}

/// WhatsApp invitations may also be sent by the foreground command. All
/// other messenger jobs are owned exclusively by the background worker.
pub(super) async fn run(db: &D1Database, env: &Env, cfg: &Value, row: Value) -> Result<()> {
    let channel = t(&row, "channel");
    let attempt = t(&row, "attempt");
    let doc = row["topic"] == "document";
    let wa_invite = channel == "whatsapp" && !doc;
    let topic = if doc {
        Topic::Document
    } else {
        Topic::Invitation
    };
    if row["state"] == "sending" {
        let stale = if wa_invite {
            "UPDATE kb_connect_delivery SET state='unknown',changed=unixepoch()
    WHERE attempt=?1 AND state='sending' AND changed<=unixepoch()-60"
        } else {
            "UPDATE kb_messenger_job SET state='unknown',changed=unixepoch()
    WHERE attempt=?1 AND state='sending' AND changed<=unixepoch()-60"
        };
        query(db, stale, &[attempt])?.run().await?;
        return Ok(());
    }
    let dest = if !delivery::usable(env, cfg, channel, topic) {
        None
    } else if channel == "telegram" {
        if row["bot"] != cfg["telegram_bot"] {
            None
        } else {
            let purpose = format!("telegram:{}", t(&row, "binding"));
            crypto::open(env, &aad(&row, &purpose), t(&row, "chat_cipher"))
                .await
                .and_then(|raw| raw.parse::<i64>().ok())
                .filter(|id| *id > 0)
                .map(|id| json!({"verifiedChat":id}))
        }
    } else {
        contact(env, &row)
            .await
            .filter(|c| channels(c).contains(&"whatsapp"))
    };
    let invite = t(&row, "invite");
    let token = crypto::open(
        env,
        &aad(&row, &format!("connect:{invite}")),
        t(&row, "token_cipher"),
    )
    .await;
    let url = token
        .filter(|x| sha256_hex(x) == t(&row, "token_hash"))
        .and_then(|x| link(&x));
    let (Some(dest), Some(url)) = (dest, url) else {
        let blocked = if wa_invite {
            "UPDATE kb_connect_delivery SET state='blocked',changed=unixepoch()
    WHERE attempt=?1 AND state IN ('pending','blocked')"
        } else {
            "UPDATE kb_messenger_job SET state='blocked',changed=unixepoch(),due=unixepoch()+300
    WHERE attempt=?1 AND state IN ('pending','blocked')"
        };
        query(db, blocked, &[attempt])?.run().await?;
        return Ok(());
    };
    let sql = if wa_invite {
        include_str!("wa_claim.sql")
    } else {
        include_str!("messenger_claim.sql")
    };
    let guard = [
        attempt,
        &row["revision"].to_string(),
        &row["cash_paid"].to_string(),
        t(&row, "contact"),
        t(&row, "token_hash"),
    ];
    if query(db, sql, &guard)?
        .first::<Value>(None)
        .await?
        .is_none()
    {
        return Ok(());
    }
    let text = match (channel, doc) {
        ("telegram", true) => {
            format!("iUmrah. Документы поездки обновлены. Откройте поездку {url}")
        }
        ("telegram", false) => format!("Уведомления iUmrah подключены. Ваша поездка {url}"),
        _ => url,
    };
    let msg = Message {
        topic,
        subject: "iUmrah",
        text: &text,
    };
    let sent = delivery::send(env, cfg, channel, &dest, msg, attempt).await;
    if wa_invite {
        query(
            db,
            COMPLETE,
            &[
                t(&row, "org"),
                t(&row, "sale"),
                invite,
                attempt,
                sent.state,
                &sent.id,
            ],
        )?
        .run()
        .await?;
    } else {
        query(
            db,
            "UPDATE kb_messenger_job SET state=?2,provider_id=NULLIF(?3,''),changed=unixepoch()
   WHERE attempt=?1 AND state='sending'",
            &[attempt, sent.state, &sent.id],
        )?
        .run()
        .await?;
    }
    Ok(())
}
