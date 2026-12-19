//! Legacy Business staff devices, isolated local Worker only.
use kepler_identity::{
    business_token, cookie, device_credentials_valid, random_token, sha256_hex, verify_staff_token,
    STAFF_COOKIE,
};
use serde_json::{json, Value};
use wasm_bindgen::JsValue;
use worker::{D1Database, D1PreparedStatement, Env, Error, Request, Response, Result};
pub const ROOT: &str = "/api/admin/hotels/security/";
const HEADER: &str = "X-Iumrah-Business-Session";
pub fn enabled(env: &Env) -> bool {
    [
        "KEPLER_IDENTITY_FIXTURE_MODE",
        "KEPLER_BUSINESS_FIXTURE_MODE",
    ]
    .iter()
    .all(|k| {
        env.var(k)
            .is_ok_and(|v| v.to_string() == "local-fixtures-v1")
    })
}
pub(crate) fn query(db: &D1Database, sql: &str, args: &[&str]) -> Result<D1PreparedStatement> {
    db.prepare(sql).bind(
        &args
            .iter()
            .map(|s| JsValue::from_str(s))
            .collect::<Vec<_>>(),
    )
}
fn invalid() -> Error {
    Error::RustError("business session unavailable".into())
}
pub(crate) fn key(env: &Env) -> String {
    crate::staff_login_http::setting(env, "IUMRAH_SESSION_SECRET")
}
fn now() -> u64 {
    js_sys::Date::now() as u64 / 1000
}
pub async fn issue(env: &Env, raw: &str) -> Result<()> {
    let c = verify_staff_token(raw, &key(env), now()).ok_or_else(invalid)?;
    let db = env.d1("BOOKINGS_DB")?;
    query(
        &db,
        "INSERT INTO kb_grant(cookie_hash,owner,version,issued,expires) VALUES(?,?,?,?,?)",
        &[
            &sha256_hex(raw),
            &c.sub,
            &c.credential_version.to_string(),
            &(c.exp - 604800).to_string(),
            &c.exp.to_string(),
        ],
    )?
    .run()
    .await?;
    Ok(())
}
pub async fn active(env: &Env, raw: &str) -> Result<bool> {
    if !enabled(env) {
        return Ok(true);
    }
    let db = env.d1("BOOKINGS_DB")?;
    Ok(query(&db,"SELECT 1 AS ok FROM kb_live WHERE cookie_hash=? AND (sid IS NOT NULL OR issued>=unixepoch()-300)",&[&sha256_hex(raw)])?.first::<Value>(None).await?.is_some())
}
pub async fn logout(env: &Env, raw: &str) -> Result<()> {
    if enabled(env) {
        let db = env.d1("BOOKINGS_DB")?;
        query(
            &db,
            "UPDATE kb_grant SET revoked=unixepoch() WHERE cookie_hash=? AND revoked IS NULL",
            &[&sha256_hex(raw)],
        )?
        .run()
        .await?;
    }
    Ok(())
}
const CURRENT:&str="SELECT g.sid,g.owner,d.main FROM kb_live g JOIN kb_device d ON d.id=g.device AND d.owner=g.owner WHERE g.cookie_hash=? AND g.token_hash=?";
pub async fn authorized(req: &Request, env: &Env, raw: &str) -> Result<bool> {
    if !enabled(env) {
        return Ok(true);
    }
    let Some(t) = req.headers().get(HEADER)? else {
        return Ok(false);
    };
    let db = env.d1("BOOKINGS_DB")?;
    Ok(query(&db, CURRENT, &[&sha256_hex(raw), &sha256_hex(&t)])?
        .first::<Value>(None)
        .await?
        .is_some())
}
pub(crate) fn fail(status: u16, code: &str) -> Result<Response> {
    Ok(Response::from_json(&json!({"ok":false,"error":code}))?.with_status(status))
}
fn date(row: &Value, k: &str) -> Result<String> {
    chrono::DateTime::from_timestamp(row[k].as_i64().ok_or_else(invalid)?, 0)
        .map(|v| v.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
        .ok_or_else(invalid)
}
fn render(row: &Value, current: &str, event: bool) -> Result<Value> {
    let mut v: Value =
        serde_json::from_str(row["info"].as_str().ok_or_else(invalid)?).map_err(|_| invalid())?;
    let primary = row["main"] == 1;
    let trusted = row["trusted"] == 1;
    v["id"] = row["sid"].clone();
    v["deviceID"] = row["device"].clone();
    v["isCurrent"] = json!(row["sid"] == current);
    v["createdAt"] = json!(date(row, "created")?);
    if event {
        v["sessionID"] = row["sid"].clone()
    } else {
        v["lastActiveAt"] = json!(date(row, "seen")?);
        v["expiresAt"] = json!(date(row, "expires")?);
        v["isPrimary"] = json!(primary);
        v["trusted"] = json!(trusted);
        v["trustLevel"] = json!(if primary {
            "primary"
        } else if trusted {
            "trusted"
        } else {
            "new"
        });
    }
    Ok(v)
}
// D1 batch serializes proof binding, replacement of prior login and the response.
// A retry cannot revive a revoked grant or switch to a different installation.
const DEVICE:&str="INSERT INTO kb_device(id,owner,installation,proof,main,trusted)
 SELECT ?1,owner,?2,?3,p,p FROM (SELECT owner,NOT EXISTS(SELECT 1 FROM kb_device d WHERE d.owner=g.owner AND main=1) p FROM kb_live g WHERE cookie_hash=?4 AND sid IS NULL AND issued>=unixepoch()-300)
 WHERE 1 ON CONFLICT(owner,installation) DO NOTHING";
const BIND:&str="UPDATE kb_grant SET (device,sid,token_hash,info,created,seen)=(d.id,?1,?2,?3,unixepoch(),unixepoch())
 FROM kb_device d WHERE kb_grant.cookie_hash=?4 AND kb_grant.sid IS NULL AND d.owner=kb_grant.owner AND d.installation=?5 AND d.proof=?6
 AND EXISTS(SELECT 1 FROM kb_live WHERE cookie_hash=?4 AND issued>=unixepoch()-300)
 AND NOT EXISTS(SELECT 1 FROM kb_grant old WHERE old.device=d.id AND (old.issued>kb_grant.issued OR old.revoked>kb_grant.issued))";
const RETIRE:&str="UPDATE kb_grant SET revoked=unixepoch() WHERE device=(SELECT device FROM kb_live WHERE cookie_hash=? AND sid=?) AND cookie_hash<>? AND revoked IS NULL";
const READ:&str="UPDATE kb_grant SET seen=unixepoch() WHERE cookie_hash=?1 AND token_hash=?2 AND cookie_hash IN (SELECT cookie_hash FROM kb_live)
 AND device IN (SELECT id FROM kb_device WHERE installation=?3 AND proof=?4)
 RETURNING sid,device,info,created,seen,expires,(SELECT main FROM kb_device WHERE id=kb_grant.device) main,(SELECT trusted FROM kb_device WHERE id=kb_grant.device) trusted";
async fn register(mut req: Request, db: &D1Database, hash: &str, key: &str) -> Result<Response> {
    if req
        .headers()
        .get("content-length")?
        .and_then(|v| v.parse::<usize>().ok())
        .is_some_and(|n| n > 16384)
    {
        return fail(413, "REQUEST_TOO_LARGE");
    }
    let bytes = req.bytes().await?;
    if bytes.len() > 16384 {
        return fail(413, "REQUEST_TOO_LARGE");
    }
    let Ok(body) = serde_json::from_slice::<Value>(&bytes) else {
        return fail(400, "INVALID_JSON");
    };
    let id = body["installationID"].as_str().unwrap_or_default();
    let secret = body["installationSecret"].as_str().unwrap_or_default();
    if !device_credentials_valid(id, secret) {
        return fail(400, "INVALID_DEVICE_IDENTITY");
    }
    let mut info = json!({"city":"","countryCode":""});
    for field in [
        "deviceName",
        "deviceModel",
        "hardwareIdentifier",
        "platform",
        "osName",
        "osVersion",
        "appVersion",
        "appBuild",
        "locale",
        "timeZone",
    ] {
        let val = body[field].as_str().unwrap_or_default();
        if val.len() > 256 || val.chars().any(char::is_control) {
            return fail(400, "INVALID_DEVICE_METADATA");
        }
        info[field] = json!(val);
    }
    let installation = sha256_hex(id);
    let proof = sha256_hex(&format!("{id}:{secret}"));
    let token = business_token(key, hash, &proof).ok_or_else(invalid)?;
    if req
        .headers()
        .get(HEADER)?
        .is_some_and(|s| !kepler_identity::secret_eq(&s, &token))
    {
        return fail(401, "SESSION_REAUTH_REQUIRED");
    }
    let digest = sha256_hex(&token);
    let sid = random_token().ok_or_else(invalid)?;
    let mut batch = db
        .batch(vec![
            query(
                db,
                DEVICE,
                &[
                    &random_token().ok_or_else(invalid)?,
                    &installation,
                    &proof,
                    hash,
                ],
            )?,
            query(
                db,
                BIND,
                &[
                    &sid,
                    &digest,
                    &info.to_string(),
                    hash,
                    &installation,
                    &proof,
                ],
            )?,
            query(db, RETIRE, &[hash, &sid, hash])?,
            query(db, READ, &[hash, &digest, &installation, &proof])?,
        ])
        .await?;
    let Some(row) = batch.pop().ok_or_else(invalid)?.results::<Value>()?.pop() else {
        return fail(401, "SESSION_REAUTH_REQUIRED");
    };
    let current = row["sid"].as_str().ok_or_else(invalid)?;
    Ok(Response::from_json(
        &json!({"ok":true,"sessionToken":token,"currentSession":render(&row,current,false)?}),
    )?
    .with_status(if current == sid { 201 } else { 200 }))
}
const SESSIONS:&str="SELECT g.sid,g.device,g.info,g.created,g.seen,g.expires,d.main,d.trusted FROM kb_live g JOIN kb_device d ON d.id=g.device WHERE g.owner=(SELECT owner FROM kb_live WHERE sid=?1) ORDER BY d.main DESC,(g.sid=?1) DESC,g.seen DESC";
const EVENTS:&str="SELECT sid,device,info,created FROM kb_grant WHERE owner=(SELECT owner FROM kb_live WHERE sid=?) AND sid IS NOT NULL ORDER BY created DESC,rowid DESC LIMIT ?";
const APPROVE:&str="UPDATE kb_device SET trusted=1 WHERE id=(SELECT device FROM kb_live WHERE sid=?1) AND owner=(SELECT g.owner FROM kb_live g JOIN kb_device d ON g.device=d.id WHERE g.sid=?2 AND d.main=1) RETURNING id";
const REVOKE:&str="UPDATE kb_grant SET revoked=unixepoch() WHERE sid=?1 AND sid IN (SELECT sid FROM kb_live) AND owner=(SELECT g.owner FROM kb_live g JOIN kb_device d ON g.device=d.id WHERE g.sid=?2 AND (g.sid=?1 OR d.main=1)) RETURNING sid";
const OTHERS:&str="UPDATE kb_grant SET revoked=unixepoch() WHERE sid IS NOT ?1 AND revoked IS NULL AND owner=(SELECT g.owner FROM kb_live g JOIN kb_device d ON g.device=d.id WHERE g.sid=?1 AND d.main=1)";
pub async fn dispatch(req: Request, env: &Env) -> Result<Response> {
    if !enabled(env) {
        return fail(503, "BUSINESS_PREVIEW_DISABLED");
    }
    let path = req.path();
    let parts = path.trim_start_matches(ROOT).split('/').collect::<Vec<_>>();
    let expected = match parts.as_slice() {
        ["sessions"] | ["events"] => "GET",
        ["sessions", "register"] | ["sessions", _, "approve"] => "POST",
        ["sessions", s] if !s.is_empty() => "DELETE",
        _ => return fail(404, "NOT_FOUND"),
    };
    if req.method().to_string() != expected {
        let mut r = fail(405, "METHOD_NOT_ALLOWED")?;
        r.headers_mut().set("allow", expected)?;
        return Ok(r);
    }
    if req.headers().get("sec-fetch-site")?.as_deref() == Some("cross-site")
        || req.headers().get("origin")?.is_some_and(|o| {
            !req.url()
                .is_ok_and(|u| u.origin().ascii_serialization() == o)
        })
    {
        return fail(403, "ORIGIN_NOT_ALLOWED");
    }
    let Some(raw) = cookie(
        &req.headers().get("cookie")?.unwrap_or_default(),
        STAFF_COOKIE,
    ) else {
        return fail(401, "SESSION_REAUTH_REQUIRED");
    };
    let secret = key(env);
    if verify_staff_token(&raw, &secret, now()).is_none() {
        return fail(401, "SESSION_REAUTH_REQUIRED");
    }
    let db = env.d1("BOOKINGS_DB")?;
    let hash = sha256_hex(&raw);
    if parts == ["sessions", "register"] {
        return register(req, &db, &hash, &secret).await;
    }
    let token = req.headers().get(HEADER)?.unwrap_or_default();
    let Some(actor) = query(&db, CURRENT, &[&hash, &sha256_hex(&token)])?
        .first::<Value>(None)
        .await?
    else {
        return fail(401, "BUSINESS_SESSION_REQUIRED");
    };
    let sid = actor["sid"].as_str().ok_or_else(invalid)?;
    if expected == "GET" {
        let events = parts[0] == "events";
        let stmt = if events {
            let limit = req
                .url()?
                .query_pairs()
                .find(|(k, _)| k == "limit")
                .and_then(|(_, s)| s.parse::<i32>().ok())
                .unwrap_or(8)
                .clamp(1, 20);
            query(&db, EVENTS, &[sid, &limit.to_string()])?
        } else {
            query(&db, SESSIONS, &[sid])?
        };
        let items = stmt
            .all()
            .await?
            .results::<Value>()?
            .iter()
            .map(|v| render(v, sid, events))
            .collect::<Result<Vec<_>>>()?;
        return if events {
            Response::from_json(&json!({"ok":true,"currentSessionID":sid,"events":items}))
        } else {
            Response::from_json(
                &json!({"ok":true,"currentSessionID":sid,"sessions":items,"inactivityDays":7,"policy":"absolute_7_days"}),
            )
        };
    }
    let approve = expected == "POST";
    let target = if parts[1] == "current" { sid } else { parts[1] };
    if (approve || target != sid) && actor["main"] != 1 {
        return fail(403, "PRIMARY_SESSION_REQUIRED");
    }
    if !approve && target == "others" {
        query(&db, OTHERS, &[sid])?.run().await?;
    } else if query(&db, if approve { APPROVE } else { REVOKE }, &[target, sid])?
        .first::<Value>(None)
        .await?
        .is_none()
    {
        return fail(404, "SESSION_NOT_FOUND");
    }
    Response::from_json(&json!({"ok":true,"signedOut":!approve && target==sid}))
}
