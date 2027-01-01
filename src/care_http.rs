//! Canonical Care endpoints; isolated fixtures only until cutover.
pub const ACCOUNT: &str = r#"SELECT s.pilgrim_id
     FROM iumrah_account_sessions s
     WHERE s.token_hash=?1 AND s.revoked_at IS NULL AND s.expires_at>?2
     LIMIT 1"#;
pub const SCHEMA: &str = r#"CREATE TABLE IF NOT EXISTS iumrah_care_package_requests (
    id TEXT PRIMARY KEY NOT NULL,
    request_type TEXT NOT NULL DEFAULT 'CARE_BUILD',
    status TEXT NOT NULL DEFAULT 'CARE_REQUEST',
    source TEXT NOT NULL DEFAULT 'ios',
    locale TEXT NOT NULL,
    contact_name TEXT NOT NULL,
    contact_phone TEXT NOT NULL,
    contact_telegram TEXT,
    account_id TEXT,
    origin_code TEXT NOT NULL,
    timing_mode TEXT NOT NULL,
    preferred_month TEXT,
    flexible_window_days INTEGER,
    exact_start_date TEXT,
    exact_end_date TEXT,
    adults INTEGER NOT NULL,
    children INTEGER NOT NULL,
    infants INTEGER NOT NULL,
    rooms INTEGER NOT NULL,
    scope TEXT NOT NULL,
    first_saudi_city TEXT,
    priority TEXT NOT NULL,
    hotel_class INTEGER NOT NULL,
    transfer_preference TEXT NOT NULL,
    direct_flights_preferred INTEGER NOT NULL DEFAULT 0,
    checked_baggage_preferred INTEGER NOT NULL DEFAULT 1,
    include_ziyarat INTEGER NOT NULL DEFAULT 1,
    include_esim INTEGER NOT NULL DEFAULT 1,
    guide_preference TEXT NOT NULL DEFAULT 'voice',
    budget_usd INTEGER,
    notes TEXT,
    payload_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    response_due_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
  )"#;
pub const INSERT: &str = r#"INSERT OR IGNORE INTO iumrah_care_package_requests (
      id,request_type,status,source,locale,contact_name,contact_phone,contact_telegram,account_id,
      origin_code,timing_mode,preferred_month,flexible_window_days,exact_start_date,exact_end_date,
      adults,children,infants,rooms,scope,first_saudi_city,priority,hotel_class,transfer_preference,
      direct_flights_preferred,checked_baggage_preferred,include_ziyarat,include_esim,guide_preference,
      budget_usd,notes,payload_json,created_at,response_due_at,updated_at
    ) VALUES (
      ?1,'CARE_BUILD','CARE_REQUEST',?32,?2,?3,?4,?5,?6,
      ?7,?8,?9,?10,?11,?12,
      ?13,?14,?15,?16,?17,?18,?19,?20,?21,
      ?22,?23,?24,?25,?26,
      ?27,?28,?29,?30,?31,?30
    )"#;
pub const LIST_STATUS: &str = r#"SELECT * FROM iumrah_care_package_requests WHERE status=?1 ORDER BY created_at DESC LIMIT ?2"#;
pub const LIST: &str =
    r#"SELECT * FROM iumrah_care_package_requests ORDER BY created_at DESC LIMIT ?1"#;
pub const STATUS_INDEX:&str="CREATE INDEX IF NOT EXISTS idx_iumrah_care_requests_status_due ON iumrah_care_package_requests(status,response_due_at)";
pub const KEY_INDEX:&str="CREATE UNIQUE INDEX IF NOT EXISTS idx_care_request_client_key ON iumrah_care_package_requests(json_extract(payload_json, '$.clientRequestID')) WHERE json_valid(payload_json)";
pub const EXISTING:&str="SELECT id,status,created_at,response_due_at,payload_json,source FROM iumrah_care_package_requests WHERE json_valid(payload_json) AND json_extract(payload_json,'$.clientRequestID')=? LIMIT 1";
pub const UPDATE: &str =
    "UPDATE iumrah_care_package_requests SET status=?1,updated_at=?2 WHERE id=?3";
use kepler_identity::{
    bearer, cookie, sha256_hex, staff_version_matches, verify_staff_token, STAFF_COOKIE,
};
use kepler_package::care;
use serde_json::{json, Value};
use wasm_bindgen::JsValue;
use worker::{D1Database, Env, Request, Response, Result};
const PUBLIC: &str = "/api/package/care-requests";
const ADMIN: &str = "/api/admin/package/care-requests";
pub fn is_path(p: &str) -> bool {
    p == PUBLIC
        || p == ADMIN
        || p.strip_prefix("/api/admin/package/care-requests/")
            .is_some_and(care::valid_id)
}
fn s(v: &str) -> JsValue {
    JsValue::from_str(v)
}
fn v(x: &Value) -> JsValue {
    match x {
        Value::String(t) => s(t),
        Value::Number(n) => JsValue::from_f64(n.as_f64().unwrap_or(0.)),
        Value::Bool(b) => JsValue::from_f64(if *b { 1. } else { 0. }),
        _ => JsValue::NULL,
    }
}
fn opt(x: &Value) -> JsValue {
    if x.as_str() == Some("") {
        JsValue::NULL
    } else {
        v(x)
    }
}
fn err(status: u16, error: &str) -> Result<Response> {
    Ok(Response::from_json(&json!({"ok":false,"error":error}))?.with_status(status))
}
pub(crate) fn request_id(created:&str) -> Result<String> {
    let bytes = kepler_identity::random_staff_hex()
        .ok_or_else(|| worker::Error::RustError("entropy unavailable".into()))?;
    let alphabet = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let suffix: String = (0..7)
        .map(|i| {
            alphabet[u8::from_str_radix(&bytes[i * 2..i * 2 + 2], 16).unwrap() as usize
                % alphabet.len()] as char
        })
        .collect();
    Ok(format!("CARE-{}-{suffix}", &created[..4]))
}
pub(crate) fn date(ms: f64) -> Result<String> {
    js_sys::Date::new(&JsValue::from_f64(ms))
        .to_iso_string()
        .as_string()
        .ok_or_else(|| worker::Error::RustError("clock unavailable".into()))
}
pub(crate) async fn schema(db: &D1Database) -> Result<()> {
    for q in [SCHEMA, STATUS_INDEX, KEY_INDEX] {
        db.prepare(q).run().await?;
    }
    Ok(())
}
pub(crate) async fn staff_actor(req: &Request, env: &Env) -> Result<Option<String>> {
    let Some(token) = cookie(
        &req.headers().get("cookie")?.unwrap_or_default(),
        STAFF_COOKIE,
    ) else {
        return Ok(None);
    };
    let secret = crate::staff_login_http::setting(env, "IUMRAH_SESSION_SECRET");
    let Some(claims) = verify_staff_token(&token, &secret, (js_sys::Date::now() / 1000.) as u64)
    else {
        return Ok(None);
    };
    if !crate::business_http::authorized(req, env, &token).await? {
        return Ok(None);
    }
    Ok(staff_version_matches(
        &claims,
        crate::storage::Storage::new(env).staff_version().await?,
    ).then_some(claims.sub))
}
pub(crate) async fn staff(req: &Request, env: &Env) -> Result<bool> {
    Ok(staff_actor(req, env).await?.is_some())
}
async fn body(req: &mut Request) -> Result<Option<Value>> {
    let bytes = req.bytes().await?;
    if bytes.len() > 262144 {
        return Ok(None);
    };
    Ok(serde_json::from_slice(&bytes).ok())
}
pub async fn dispatch(mut req: Request, env: &Env) -> Result<Response> {
    if !crate::client_runtime::live(env) && !crate::package_admin::live(env) && env
        .var("KEPLER_CARE_FIXTURE_MODE")
        .ok()
        .map(|v| v.to_string())
        .as_deref()
        != Some("local-fixtures-v1")
    {
        return err(503, "CARE_PREVIEW_DISABLED");
    }
    let path = req.path();
    let method = req.method().to_string();
    if path != PUBLIC && !staff(&req, env).await? {
        return err(401, "UNAUTHORIZED");
    }
    if !matches!(
        (path.as_str(), method.as_str()),
        (PUBLIC, "POST") | (ADMIN, "GET")
    ) && !(path.starts_with(&format!("{ADMIN}/")) && method == "PATCH")
    {
        return err(405, "METHOD_NOT_ALLOWED");
    }
    if method == "PATCH"
        && (req.headers().get("sec-fetch-site")?.as_deref() == Some("cross-site")
            || req.headers().get("origin")?.is_some_and(|o| {
                !req.url()
                    .is_ok_and(|u| u.origin().ascii_serialization() == o)
            }))
    {
        return err(403, "ORIGIN_NOT_ALLOWED");
    }
    let Ok(db) = env.d1("HOTELS_DB") else {
        return err(503, "HOTELS_DB_NOT_CONFIGURED");
    };
    if path == ADMIN {
        let url = req.url()?;
        let mut limit_value = None;
        let mut status = None;
        for (k, val) in url.query_pairs() {
            if k == "limit" && limit_value.is_none() {
                limit_value = Some(val.into_owned())
            } else if k == "status" && status.is_none() {
                status = Some(val.into_owned())
            }
        }
        let limit = JsValue::from_f64(care::limit(limit_value.as_deref()) as f64);
        let status = care::status_filter(status.as_deref().unwrap_or(""));
        schema(&db).await?;
        let q = if status.is_empty() {
            db.prepare(LIST).bind(&[limit])?
        } else {
            db.prepare(LIST_STATUS).bind(&[s(&status), limit])?
        };
        let mut requests = q.all().await?.results::<Value>()?;
        // The ticket stays readable if the live family source is offline.
        // In that case no private trip attributes are attached.
        let _ = crate::family_http::care::attach_staff(env, &db, &mut requests).await;
        let mut response = Response::from_json(&json!({"ok":true,"requests":requests}))?;
        response.headers_mut().set("cache-control", "private, no-store")?;
        return Ok(response);
    }
    let Some(body) = body(&mut req).await? else {
        return err(400, "INVALID_JSON");
    };
    if method == "PATCH" {
        let id = path.rsplit('/').next().unwrap_or("");
        let Some(status) = care::status(&body["status"]) else {
            return err(400, "INVALID_CARE_REQUEST_STATUS");
        };
        schema(&db).await?;
        let now = date(js_sys::Date::now())?;
        let changes = db
            .prepare(UPDATE)
            .bind(&[s(&status), s(&now), s(id)])?
            .run()
            .await?
            .meta()?
            .and_then(|m| m.changes)
            .unwrap_or(0);
        if changes < 1 {
            return err(404, "CARE_REQUEST_NOT_FOUND");
        }
        return Response::from_json(
            &json!({"ok":true,"requestID":id,"status":status,"updatedAt":now}),
        );
    }
    let mut n = match care::normalize(&body) {
        Ok(n) => n,
        Err(code) => return err(400, code),
    };
    let source = if body["source"] == "telegram" {
        "telegram"
    } else {
        "ios"
    };
    schema(&db).await?;
    let now = js_sys::Date::now();
    let created = date(now)?;
    let due = date(now + 7200000.)?;
    if let Some(token) = bearer(&req.headers().get("authorization")?.unwrap_or_default()) {
        if let Some(row) = db
            .prepare(ACCOUNT)
            .bind(&[s(&sha256_hex(token)), s(&created)])?
            .first::<Value>(None)
            .await?
        {
            if let Some(id) = row["pilgrim_id"].as_u64().filter(|v| *v > 0) {
                n["accountID"] = json!(format!("{id:08}"));
            }
        }
    }
    let id = request_id(&created)?;
    let name = [
        n["firstName"].as_str().unwrap_or(""),
        n["lastName"].as_str().unwrap_or(""),
    ]
    .into_iter()
    .filter(|v| !v.is_empty())
    .collect::<Vec<_>>()
    .join(" ");
    // Use JS JSON encoding only for the wire representation (ordering of numeric keys).
    let payload = js_sys::JSON::parse(&n.to_string())
        .ok()
        .and_then(|v| js_sys::JSON::stringify(&v).ok())
        .and_then(|v| v.as_string())
        .ok_or_else(|| worker::Error::RustError("json unavailable".into()))?;
    let args = [
        s(&id),
        v(&n["locale"]),
        s(&name),
        v(&n["phone"]),
        opt(&n["telegram"]),
        v(&n["accountID"]),
        v(&n["originCode"]),
        v(&n["timingMode"]),
        v(&n["preferredMonth"]),
        v(&n["flexibleWindowDays"]),
        v(&n["exactStartDate"]),
        v(&n["exactEndDate"]),
        v(&n["adults"]),
        v(&n["children"]),
        v(&n["infants"]),
        v(&n["rooms"]),
        v(&n["scope"]),
        v(&n["firstSaudiCity"]),
        v(&n["priority"]),
        v(&n["hotelClass"]),
        v(&n["transferPreference"]),
        v(&n["directFlightsPreferred"]),
        v(&n["checkedBaggagePreferred"]),
        v(&n["includeZiyarat"]),
        v(&n["includeESIM"]),
        v(&n["guidePreference"]),
        v(&n["budgetUSD"]),
        opt(&n["notes"]),
        s(&payload),
        s(&created),
        s(&due),
        s(source),
    ];
    let changes = db
        .prepare(INSERT)
        .bind(&args)?
        .run()
        .await?
        .meta()?
        .and_then(|m| m.changes)
        .unwrap_or(0);
    if changes == 0 {
        let Some(key) = n["clientRequestID"].as_str() else {
            return err(409, "CARE_REQUEST_CREATE_FAILED");
        };
        let Some(old) = db
            .prepare(EXISTING)
            .bind(&[s(key)])?
            .first::<Value>(None)
            .await?
        else {
            return err(409, "CARE_REQUEST_KEY_CONFLICT");
        };
        if old["payload_json"].as_str() != Some(&payload) || old["source"] != source {
            return err(409, "CARE_REQUEST_KEY_CONFLICT");
        }
        return Response::from_json(
            &json!({"ok":true,"requestID":old["id"],"status":old["status"],"createdAt":old["created_at"],"responseDueAt":old["response_due_at"]}),
        );
    }
    Ok(Response::from_json(&json!({"ok":true,"requestID":id,"status":"CARE_REQUEST","createdAt":created,"responseDueAt":due}))?.with_status(201))
}
