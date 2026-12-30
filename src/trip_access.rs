//! Guest read model. Links never enter URL queries. No account session is issued.
//! No public method accepts an organization, sale, document id or passenger index.
use crate::{
    active_sale_crypto as crypto,
    active_sale_http::{aad, output, t},
    business_http::{fail, query},
    journey_ops, native_business_release as release,
};
use futures_util::StreamExt;
use kepler_identity::{bearer, random_otp, random_token, sha256_hex};
use serde::Deserialize;
use serde_json::{json, Value};
use worker::{D1Database, Env, Method, Request, Response, Result};

const PREFIX: &str = "/api/business/v1/trip-access/";
pub fn handles(path: &str) -> bool {
    path == "/connect" || path.starts_with(PREFIX)
}

pub async fn expire(db: &D1Database) -> Result<()> {
    db.prepare("DELETE FROM kb_trip_proof WHERE rowid IN (SELECT rowid FROM kb_trip_proof WHERE created<=unixepoch()-3600 LIMIT 2000)").run().await?;
    Ok(())
}

pub async fn serve(req: Request, env: &Env) -> Result<Response> {
    let mut res = match dispatch(req, env).await {
        Ok(r) => r,
        Err(_) => fail(503, "TRIP_UNAVAILABLE")?,
    };
    let h = res.headers_mut();
    h.set("cache-control", "private, no-store")?;
    h.set("x-content-type-options", "nosniff")?;
    h.set("x-robots-tag", "noindex, nofollow")?;
    h.set("referrer-policy", "no-referrer")?;
    h.set("cross-origin-resource-policy", "same-origin")?;
    h.set("x-frame-options", "DENY")?;
    Ok(res)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Identity {
    first_name: String,
    last_name: String,
    passport: String,
    channel: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Verify {
    challenge: String,
    code: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    kind: String,
    version: i64,
}
fn opaque(s: &str) -> bool {
    s.len() == 43
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}
fn nonce() -> Result<String> {
    random_token().ok_or_else(|| worker::Error::RustError("entropy unavailable".into()))
}
fn missing() -> Result<Response> {
    fail(410, "INVITATION_INACTIVE")
}
fn bad() -> Result<Response> {
    fail(400, "INVALID_REQUEST")
}
fn locked() -> Result<Response> {
    fail(401, "VERIFICATION_REQUIRED")
}
fn summary(row: &Value) -> Value {
    json!({"ok":true,"state":"reserved","title":row["title"],"category":row["category"],
        "startDay":row["start_day"],"party":row["party"],"expires":row["expires"]})
}
async fn dispatch(mut req: Request, env: &Env) -> Result<Response> {
    if !release::active(env) {
        return fail(503, "TRIP_UNAVAILABLE");
    }
    let path = req.path();
    if req.url()?.query().is_some() {
        return bad();
    }
    if path == "/connect" && req.method() == Method::Get {
        let key = nonce()?;
        let html = include_str!("../web/connect/connect.html")
            .replace("__TRIP_SCRIPT__", include_str!("../web/connect/connect.js"))
            .replace("__NONCE__", &key);
        let mut r = Response::from_html(html)?;
        r.headers_mut().set("content-security-policy",&format!("default-src 'none'; script-src 'nonce-{key}'; style-src 'nonce-{key}'; img-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"))?;
        return Ok(r);
    }
    if req.method() != Method::Post {
        return fail(405, "POST_REQUIRED");
    }
    if req.headers().get("origin")?.is_some_and(|o| {
        o != "https://iumrah.app"
            && !(release::local(env)
                && o == req
                    .url()
                    .map(|u| u.origin().ascii_serialization())
                    .unwrap_or_default())
    }) || req
        .headers()
        .get("sec-fetch-site")?
        .is_some_and(|o| o == "cross-site")
    {
        return fail(403, "ORIGIN_DENIED");
    }
    if !req.headers().get("content-type")?.is_some_and(|v| {
        v.split(';')
            .next()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("application/json"))
    }) {
        return fail(415, "JSON_REQUIRED");
    }
    let auth = req.headers().get("authorization")?.unwrap_or_default();
    let Some(token) = bearer(&auth).filter(|s| opaque(s)) else {
        return locked();
    };
    let hash = sha256_hex(token);
    let Some(action) = path.strip_prefix(PREFIX) else {
        return bad();
    };
    let mut bytes = Vec::new();
    let mut parts = req.stream()?;
    while let Some(part) = parts.next().await {
        let part = part?;
        if bytes.len() + part.len() > 2048 {
            return fail(413, "BODY_TOO_LARGE");
        }
        bytes.extend(part);
    }
    let db = env.d1("HOTELS_DB")?;
    match action {
        "challenge" => match serde_json::from_slice(&bytes) {
            Ok(data) => start(&db, env, &hash, data).await,
            _ => bad(),
        },
        "verify" => match serde_json::from_slice(&bytes) {
            Ok(data) => verify(&db, &hash, data).await,
            _ => bad(),
        },
        "document" => match serde_json::from_slice(&bytes) {
            Ok(data) => protected(&db, env, &hash, Some(data)).await,
            _ => bad(),
        },
        "preview" | "status" | "logout" => {
            if !serde_json::from_slice::<Value>(&bytes).is_ok_and(|v| v == json!({})) {
                return bad();
            }
            match action {
                "preview" => match query(
                    &db,
                    "SELECT * FROM kb_trip_open WHERE token_hash=?1",
                    &[&hash],
                )?
                .first::<Value>(None)
                .await?
                {
                    Some(row) => output(summary(&row)),
                    None => missing(),
                },
                "logout" => {
                    query(&db,"UPDATE kb_trip_proof SET access_hash=NULL,access_until=NULL WHERE access_hash=?1",&[&hash])?.run().await?;
                    output(json!({"ok":true}))
                }
                _ => protected(&db, env, &hash, None).await,
            }
        }
        _ => fail(404, "NOT_FOUND"),
    }
}
fn canonical(v: &str) -> String {
    v.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_uppercase()
}
async fn start(db: &D1Database, env: &Env, hash: &str, data: Identity) -> Result<Response> {
    if !matches!(data.channel.as_str(), "sms" | "email")
        || ![&data.first_name, &data.last_name]
            .iter()
            .all(|v| (1..=100).contains(&v.trim().chars().count()))
        || !(4..=24).contains(&data.passport.len())
        || !data.passport.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return bad();
    }
    let challenge = nonce()?;
    let id = sha256_hex(&challenge);
    // Reserve a slot before decrypting anything. Malformed names cost a request too.
    let inserted = query(
        db,
        "INSERT INTO kb_trip_proof(challenge,org,sale,invite)
     SELECT ?2,v.org,v.sale,v.invite FROM kb_trip_open v WHERE v.token_hash=?1
     AND (SELECT count(*) FROM kb_trip_proof p WHERE p.org=v.org AND p.sale=v.sale
        AND p.invite=v.invite AND p.created>unixepoch()-3600)<max(12,v.party*4)
     RETURNING created",
        &[hash, &id],
    )?
    .first::<Value>(None)
    .await?;
    let Some(s)=query(db,"SELECT v.org,v.sale AS id,v.actor,s.contact FROM kb_trip_open v JOIN kb_active_sale s ON s.org=v.org AND s.id=v.sale WHERE v.token_hash=?1",&[hash])?.first::<Value>(None).await? else{return missing()};
    if inserted.is_none() {
        return fail(429, "TRY_LATER");
    }
    let rows = query(
        db,
        "SELECT slot,revision,data FROM kb_active_traveler WHERE org=?1 AND sale=?2 LIMIT 20",
        &[t(&s, "org"), t(&s, "id")],
    )?
    .all()
    .await?
    .results::<Value>()?;
    let mut found = None;
    for row in rows {
        let slot = row["slot"].to_string();
        let Some(raw) =
            crypto::open(env, &aad(&s, &format!("traveler:{slot}")), t(&row, "data")).await
        else {
            return fail(503, "TRIP_UNAVAILABLE");
        };
        let Ok(fields) = serde_json::from_str::<Value>(&raw) else {
            return fail(503, "TRIP_UNAVAILABLE");
        };
        if fields["verified"] == true
            && canonical(t(&fields, "firstName")) == canonical(&data.first_name)
            && canonical(t(&fields, "lastName")) == canonical(&data.last_name)
            && t(&fields, "passport").eq_ignore_ascii_case(&data.passport)
        {
            if found.is_some() {
                return fail(403, "IDENTITY_MISMATCH");
            }
            found = Some((slot, row["revision"].to_string()));
        }
    }
    let Some((slot, version)) = found else {
        return fail(403, "IDENTITY_MISMATCH");
    };
    let Some(raw) = crypto::open(env, &aad(&s, "contact"), t(&s, "contact")).await else {
        return fail(503, "TRIP_UNAVAILABLE");
    };
    let Ok(contact) = serde_json::from_str::<Value>(&raw) else {
        return fail(503, "TRIP_UNAVAILABLE");
    };
    // A code is requested explicitly, only to the primary contact on file.
    // Never use a supplied destination, an emergency number or an automatic fallback.
    if t(
        &contact,
        if data.channel == "sms" {
            "phone"
        } else {
            "email"
        },
    )
    .is_empty()
    {
        return fail(409, "CHANNEL_UNAVAILABLE");
    }
    if !crate::active_sale_delivery::config(env, t(&s, "org")).is_some_and(|cfg| {
        crate::active_sale_delivery::usable(
            env,
            &cfg,
            &data.channel,
            crate::active_sale_delivery::Topic::Code,
        )
    }) {
        return fail(409, "CHANNEL_UNAVAILABLE");
    }
    let Some(code) = random_otp() else {
        return fail(503, "TRIP_UNAVAILABLE");
    };
    let Some(attempt) = crypto::uuid() else {
        return fail(503, "TRIP_UNAVAILABLE");
    };
    let mark=query(db,"UPDATE kb_trip_proof AS p SET slot=CAST(?2 AS INTEGER),traveler_version=CAST(?3 AS INTEGER)
        WHERE challenge=?1 AND EXISTS(SELECT 1 FROM kb_trip_open WHERE token_hash=?4)
        AND NOT EXISTS(SELECT 1 FROM kb_trip_proof x WHERE x.org=p.org AND x.sale=p.sale AND x.invite=p.invite
        AND x.slot=CAST(?2 AS INTEGER) AND x.created>unixepoch()-60) RETURNING created",&[&id,&slot,&version,hash])?.first::<Value>(None).await?;
    if mark.is_none() {
        return fail(429, "TRY_LATER");
    }
    if !crate::sale_delivery::send_code(env, t(&s, "org"), &data.channel, &contact, &code, &attempt)
        .await?
    {
        return fail(503, "CODE_UNAVAILABLE");
    }
    let digest = sha256_hex(&format!("trip:v1:{challenge}:{code}"));
    let sent = query(
        db,
        "UPDATE kb_trip_proof SET verifier=?2 WHERE challenge=?1 AND created>unixepoch()-300
       AND EXISTS(SELECT 1 FROM kb_trip_open WHERE token_hash=?3) RETURNING created+300 AS until",
        &[&id, &digest, hash],
    )?
    .first::<Value>(None)
    .await?;
    let Some(sent) = sent else { return missing() };
    output(json!({"ok":true,"challenge":challenge,"expires":sent["until"]}))
}
async fn verify(db: &D1Database, hash: &str, data: Verify) -> Result<Response> {
    if !opaque(&data.challenge)
        || data.code.len() != 6
        || !data.code.bytes().all(|b| b.is_ascii_digit())
    {
        return bad();
    }
    let key = nonce()?;
    let digest = sha256_hex(&format!("trip:v1:{}:{}", data.challenge, data.code));
    // One atomic write consumes the code or one of five tries. No read/compare race.
    let result=query(db,"UPDATE kb_trip_proof AS p SET
        failures=failures+(verifier<>?2), access_hash=CASE WHEN verifier=?2 THEN ?3 END,
        access_until=CASE WHEN verifier=?2 THEN unixepoch()+1200 END,
        verifier=CASE WHEN verifier<>?2 AND failures<4 THEN verifier END
      WHERE challenge=?1 AND created>unixepoch()-300 AND verifier IS NOT NULL AND failures<5 AND access_hash IS NULL
        AND EXISTS(SELECT 1 FROM kb_trip_open v JOIN kb_active_traveler t ON v.org=t.org AND v.sale=t.sale
          WHERE v.token_hash=?4 AND v.org=p.org AND v.sale=p.sale AND v.invite=p.invite AND t.slot=p.slot AND t.revision=p.traveler_version)
      RETURNING access_until",&[&sha256_hex(&data.challenge),&digest,&sha256_hex(&key),hash])?.first::<Value>(None).await?;
    if !result.is_some_and(|v| v["access_until"].is_number()) {
        return fail(403, "INVALID_CODE");
    }
    let Some(row) = verified(db, &sha256_hex(&key)).await? else {
        return locked();
    };
    output(json!({"ok":true,"access":key,"expires":row["until"]}))
}
async fn verified(db: &D1Database, hash: &str) -> Result<Option<Value>> {
    query(db,"SELECT v.org,v.sale,v.slot,v.paid,b.total,min(v.access_until,v.expires) AS until FROM kb_trip_verified v JOIN kb_collection_balance b ON b.org=v.org AND b.id=v.sale AND b.paid=v.paid AND b.paid BETWEEN 0 AND b.total WHERE v.access_hash=?1",&[hash])?.first::<Value>(None).await
}
async fn protected(
    db: &D1Database,
    env: &Env,
    hash: &str,
    doc: Option<Document>,
) -> Result<Response> {
    let Some(row) = verified(db, hash).await? else {
        return locked();
    };
    let (org, sale) = (t(&row, "org"), t(&row, "sale"));
    let Some(slot) = row["slot"].as_i64() else {
        return locked();
    };
    if let Some(d) = doc {
        if !matches!(d.kind.as_str(), "voucher" | "ticket" | "visa") || d.version <= 0 {
            return bad();
        }
        let Some(mut item) =
            journey_ops::public_document(db, env, org, sale, slot, &d.kind, d.version).await?
        else {
            return fail(404, "DOCUMENT_UNAVAILABLE");
        };
        if verified(db, hash).await?.is_none() {
            return locked();
        }
        item["ok"] = json!(true);
        return output(item);
    }
    let journey = journey_ops::public_info(db, env, org, sale, slot).await?;
    let Some(now) = verified(db, hash).await? else {
        return locked();
    };
    let (Some(total), Some(paid)) = (now["total"].as_i64(), now["paid"].as_i64()) else {
        return locked();
    };
    output(
        json!({"ok":true,"currency":"USD","totalMinor":total,"paidMinor":paid,"dueMinor":total-paid,
        "expires":now["until"],"journey":journey}),
    )
}
