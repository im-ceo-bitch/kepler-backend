//! Guest verification for bookings and recovery. Channel selects only static SQL identifiers.
use crate::{
    client_booking_http::{fail, field, read_body, s},
    contact_delivery, quote_gateway_http as quote,
};
use chrono::SecondsFormat;
use kepler_identity::{contact, guest, random_hex_32, random_otp, secret_eq, sha256_hex};
use serde_json::{json, Value};
use worker::{D1Database, Env, Error, Request, Response, Result};

#[derive(Clone, Copy, PartialEq)]
pub enum Channel {
    Sms,
    Email,
}
impl Channel {
    pub fn parse(v: &str) -> Option<Self> {
        match v {
            "sms" => Some(Self::Sms),
            "email" => Some(Self::Email),
            _ => None,
        }
    }
    pub fn key(self) -> &'static str {
        if self == Self::Sms {
            "phone"
        } else {
            "email"
        }
    }
    pub fn table(self) -> &'static str {
        if self == Self::Sms {
            "iumrah_guest_booking_phone_challenges"
        } else {
            "iumrah_guest_booking_email_challenges"
        }
    }
    pub fn normalize(self, v: &str) -> Option<String> {
        match self {
            Self::Sms
                if v.len() <= 40
                    && v.chars().all(|c| c.is_ascii_digit() || "+ ()-".contains(c)) =>
            {
                Some(contact::normalize_phone(v)).filter(|p| contact::valid_uzbek_phone(p))
            }
            Self::Email if v.chars().count() <= 254 && !v.contains(['<', '>']) => {
                contact::normalize_email(v).filter(|x| {
                    x.split_once('@')
                        .is_some_and(|(_, d)| d.split('.').all(|x| !x.is_empty()))
                })
            }
            _ => None,
        }
    }
    pub fn stamp(self) -> &'static str {
        if self == Self::Sms {
            "phoneVerifiedAt"
        } else {
            "emailVerifiedAt"
        }
    }
    pub fn project(self, b: &mut Value, contact: &str, at: &str) {
        b["pilgrimProfile"][self.key()] = json!(contact);
        b["pilgrimProfile"][self.stamp()] = json!(at);
    }
}
enum Route<'a> {
    Start(Channel),
    Confirm(Channel),
    Attach(Channel, &'a str),
}
fn parse(path: &str) -> Option<Route<'_>> {
    if let Some(rest) = path.strip_prefix("/api/package/booking-contact/") {
        let (kind, verb) = rest.split_once('/')?;
        let channel = Channel::parse(kind)?;
        return match verb {
            "start" => Some(Route::Start(channel)),
            "confirm" => Some(Route::Confirm(channel)),
            _ => None,
        };
    }
    let (id, verb) = path
        .strip_prefix("/api/package/booking/")?
        .split_once('/')?;
    if !quote::valid_booking_id(id) {
        return None;
    }
    match verb {
        "verified-phone" => Some(Route::Attach(Channel::Sms, id)),
        "verified-email" => Some(Route::Attach(Channel::Email, id)),
        _ => None,
    }
}
pub fn is_path(path: &str) -> bool {
    parse(path).is_some()
}
pub async fn dispatch(mut req: Request, env: &Env) -> Result<Response> {
    if req.method().to_string() != "POST" {
        let mut r = fail(405, "METHOD_NOT_ALLOWED")?;
        r.headers_mut().set("allow", "POST")?;
        return Ok(r);
    }
    let body = match read_body(&mut req, 8192).await? {
        Ok(v) => v,
        Err(r) => return Ok(r),
    };
    let db = env.d1("HOTELS_DB")?;
    let path = req.path();
    match parse(&path) {
        Some(Route::Start(c)) => start(&req, env, &db, c, &body).await,
        Some(Route::Confirm(c)) => confirm(&db, c, &body).await,
        Some(Route::Attach(c, id)) => attach(&req, env, &db, c, id, &body).await,
        None => fail(404, "NOT_FOUND"),
    }
}
fn entropy() -> Error {
    Error::RustError("entropy unavailable".into())
}
fn offset(t: chrono::DateTime<chrono::Utc>, mins: i64) -> String {
    (t + chrono::Duration::minutes(mins)).to_rfc3339_opts(SecondsFormat::Millis, true)
}
async fn start(
    req: &Request,
    env: &Env,
    db: &D1Database,
    c: Channel,
    b: &Value,
) -> Result<Response> {
    let sms = c == Channel::Sms;
    let Some(to) = c.normalize(field(b, c.key())) else {
        return fail(
            400,
            if sms {
                "PHONE_INVALID_OR_UNSUPPORTED"
            } else {
                "EMAIL_INVALID"
            },
        );
    };
    // No fixed or echoed OTP. Local tests preseed a challenge and cannot contact providers.
    if !crate::client_runtime::live(env)
        || quote::setting(env, "KEPLER_IDENTITY_PROVIDER_MODE") != "live-v1"
        || !contact_delivery::configured(env, sms)
    {
        return fail(
            503,
            if sms {
                "SMS_DELIVERY_NOT_CONFIGURED"
            } else {
                "EMAIL_DELIVERY_NOT_CONFIGURED"
            },
        );
    }
    let ip = req.headers().get("cf-connecting-ip")?.unwrap_or_default();
    let ip_hash = if ip.is_empty() {
        String::new()
    } else {
        sha256_hex(&ip)
    };
    let table = c.table();
    let key = c.key();
    let id = format!(
        "book-{}-{}",
        if sms { "sms" } else { "email" },
        random_hex_32().ok_or_else(entropy)?
    );
    let code = random_otp().ok_or_else(entropy)?;
    let salt = random_hex_32().ok_or_else(entropy)?;
    let hash = guest::digest(&code, &salt).ok_or_else(entropy)?;
    let (t, now) = quote::clock()?;
    let expires = offset(t, 10);
    let sql = format!(
        "INSERT INTO {table}(id,{key},salt,code_hash,created_at,expires_at,ip_hash)
    SELECT ?1,?2,?3,?4,?5,?6,?7 WHERE (SELECT COUNT(*) FROM {table}
    WHERE created_at>?8 AND ({key}=?2 OR (ip_hash<>'' AND ip_hash=?7)))<5 RETURNING id"
    );
    if db
        .prepare(&sql)
        .bind(&[
            s(&id),
            s(&to),
            s(&salt),
            s(&hash),
            s(&now),
            s(&expires),
            s(&ip_hash),
            s(&offset(t, -60)),
        ])?
        .first::<Value>(None)
        .await?
        .is_none()
    {
        return fail(
            429,
            if sms {
                "SMS_RATE_LIMITED"
            } else {
                "EMAIL_RATE_LIMITED"
            },
        );
    }
    let delivered = if sms {
        matches!(contact_delivery::sms(env, &to, &code).await, Ok(Some(_)))
    } else {
        contact_delivery::email(env, &to, &code, field(b, "locale"), false)
            .await
            .unwrap_or(false)
    };
    if !delivered {
        db.prepare(&format!("UPDATE {table} SET attempts=5 WHERE id=?1"))
            .bind(&[s(&id)])?
            .run()
            .await?;
        return fail(
            503,
            if sms {
                "SMS_DELIVERY_UNAVAILABLE"
            } else {
                "EMAIL_DELIVERY_UNAVAILABLE"
            },
        );
    }
    Response::from_json(&json!({"ok":true,"challengeID":id,"expiresAt":expires}))
}
async fn confirm(db: &D1Database, c: Channel, b: &Value) -> Result<Response> {
    let key = c.key();
    let table = c.table();
    let id = field(b, "challengeID");
    let code = field(b, "code");
    if !(8..=120).contains(&id.len())
        || code.len() != 6
        || !code.bytes().all(|v| v.is_ascii_digit())
    {
        return fail(400, "CODE_INVALID");
    }
    let (_, now) = quote::clock()?;
    let read=format!("SELECT {key},salt,code_hash FROM {table} WHERE id=?1 AND attempts<5 AND expires_at>?2 AND verified_at IS NULL");
    let Some(row) = db
        .prepare(&read)
        .bind(&[s(id), s(&now)])?
        .first::<Value>(None)
        .await?
    else {
        return fail(400, "CODE_EXPIRED_OR_INVALID");
    };
    let salt = field(&row, "salt");
    let digest = guest::digest(code, salt).ok_or_else(entropy)?;
    if !secret_eq(&digest, field(&row, "code_hash")) {
        db.prepare(&format!("UPDATE {table} SET attempts=attempts+1 WHERE id=?1 AND attempts<5 AND verified_at IS NULL")).bind(&[s(id)])?.run().await?;
        return fail(400, "CODE_INVALID");
    }
    let proof = random_hex_32().ok_or_else(entropy)?;
    let (t, now) = quote::clock()?;
    let expiry = offset(t, 15);
    let claim=format!("UPDATE {table} SET verified_at=?1,verification_token_hash=?2,proof_expires_at=?3
    WHERE id=?4 AND verified_at IS NULL AND attempts<5 AND expires_at>?1 AND code_hash=?5 AND salt=?6 RETURNING {key}");
    let Some(row) = db
        .prepare(&claim)
        .bind(&[
            s(&now),
            s(&sha256_hex(&proof)),
            s(&expiry),
            s(id),
            s(&digest),
            s(salt),
        ])?
        .first::<Value>(None)
        .await?
    else {
        return fail(409, "CODE_ALREADY_USED");
    };
    Response::from_json(
        &json!({"ok":true,(key):row[key],"verificationToken":proof,"expiresAt":expiry}),
    )
}
pub async fn subscribe(db: &D1Database, id: &str, to: &str, locale: &str, at: &str) -> Result<()> {
    let sql="INSERT INTO iumrah_booking_email_subscriptions(booking_id,email,locale,verified_at) VALUES(?1,?2,?3,?4)
   ON CONFLICT(booking_id) DO UPDATE SET locale=excluded.locale,verified_at=excluded.verified_at
   WHERE email=excluded.email";
    db.prepare(sql)
        .bind(&[s(id), s(to), s(contact::email_locale(locale)), s(at)])?
        .run()
        .await?;
    Ok(())
}
async fn attach(
    req: &Request,
    env: &Env,
    db: &D1Database,
    c: Channel,
    id: &str,
    b: &Value,
) -> Result<Response> {
    let raw = field(b, "verificationToken");
    if !kepler_package::guest::proof(raw) {
        return fail(400, "PROOF_INVALID");
    }
    let token = req.headers().get("x-booking-token")?.unwrap_or_default();
    if !(24..=128).contains(&token.len()) {
        return fail(401, "BOOKING_AUTH_INVALID");
    }
    let bookings = env.d1("BOOKINGS_DB")?;
    let token_hash = sha256_hex(&token);
    let Some(row) = bookings
        .prepare(quote::AUTH)
        .bind(&[s(id), s(&token_hash)])?
        .first::<Value>(None)
        .await?
    else {
        return fail(401, "BOOKING_AUTH_INVALID");
    };
    let key = c.key();
    let table = c.table();
    let at = c.stamp();
    let original = field(&row, "payload_json");
    let Ok(mut payload) = serde_json::from_str::<Value>(original) else {
        return fail(409, "BOOKING_JSON_INVALID");
    };
    if !payload.is_object()
        || !(payload["pilgrimProfile"].is_null() || payload["pilgrimProfile"].is_object())
    {
        return fail(409, "BOOKING_JSON_INVALID");
    }
    let (_, now) = quote::clock()?;
    // A proof can serve exactly one booking. Partial writes can be resumed for that booking only.
    let sql = format!(
        "UPDATE {table} SET consumed_at=COALESCE(consumed_at,?1),booking_id=?2
    WHERE verification_token_hash=?3 AND verified_at IS NOT NULL AND proof_expires_at>?1
      AND ((booking_id IS NULL AND consumed_at IS NULL) OR booking_id=?2)
      AND (?4='' OR {key}=?4) RETURNING {key},verified_at"
    );
    let prev = if !field(&payload["pilgrimProfile"], at).is_empty() {
        field(&payload["pilgrimProfile"], key)
    } else {
        ""
    };
    let Some(proof) = db
        .prepare(&sql)
        .bind(&[s(&now), s(id), s(&sha256_hex(raw)), s(prev)])?
        .first::<Value>(None)
        .await?
    else {
        return fail(400, "PROOF_EXPIRED_OR_INVALID");
    };
    let to = field(&proof, key);
    let verified = field(&proof, "verified_at");
    if prev.is_empty() {
        c.project(&mut payload, to, verified);
        let sql="UPDATE bookings SET payload_json=?1,updated_at=?2 WHERE id=?3 AND access_token_hash=?4 AND payload_json=?5 RETURNING id";
        if bookings
            .prepare(sql)
            .bind(&[
                s(&payload.to_string()),
                s(&now),
                s(id),
                s(&token_hash),
                s(original),
            ])?
            .first::<Value>(None)
            .await?
            .is_none()
        {
            return fail(409, "BOOKING_CHANGED_RETRY");
        }
    }
    if c == Channel::Email {
        subscribe(db, id, to, field(b, "locale"), verified).await?;
    }
    Response::from_json(&json!({"ok":true,"verified":true,(key):to}))
}
