//! Port of parseDevice/bindCurrentSession/register from client-account-security.ts.
//! No schema change. Each write repeats live session/owner/device guards inside a D1 batch.
use crate::storage::Storage;
use kepler_identity::{bearer, random_token, sha256_hex, LoginDevice};
use serde_json::{json, Value};
use wasm_bindgen::JsValue;
use worker::{Env, Request, Response, Result};

pub const REGISTER_DEVICE: &str = "INSERT INTO iumrah_client_devices(id,pilgrim_id,installation_id,secret_hash,name,model,platform,os_version,app_version,locale,created_at,first_seen_at,last_seen_at,last_city,last_region,last_country) SELECT ?6,?2,?4,?5,?7,?8,?9,?10,?11,?12,?3,?3,?3,?13,?14,?15 WHERE EXISTS(SELECT 1 FROM iumrah_account_sessions s WHERE s.token_hash=?1 AND s.pilgrim_id=?2 AND s.revoked_at IS NULL AND s.expires_at>?3) AND NOT EXISTS(SELECT 1 FROM iumrah_client_devices x WHERE x.pilgrim_id=?2 AND x.installation_id=?4 AND x.secret_hash<>?5) AND NOT EXISTS(SELECT 1 FROM iumrah_client_session_bindings b WHERE b.token_hash=?1 AND (b.pilgrim_id<>?2 OR (b.device_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM iumrah_client_devices x WHERE x.id=b.device_id AND x.pilgrim_id=?2 AND x.installation_id=?4 AND x.secret_hash=?5)))) ON CONFLICT(pilgrim_id,installation_id) DO UPDATE SET name=excluded.name,model=excluded.model,platform=excluded.platform,os_version=excluded.os_version,app_version=excluded.app_version,locale=excluded.locale,last_seen_at=excluded.last_seen_at,last_city=excluded.last_city,last_region=excluded.last_region,last_country=excluded.last_country,revoked_at=NULL WHERE iumrah_client_devices.secret_hash=excluded.secret_hash RETURNING id";
pub const RETIRE_DUPLICATES: &str = "UPDATE iumrah_account_sessions SET revoked_at=?3 WHERE pilgrim_id=?2 AND token_hash<>?1 AND revoked_at IS NULL AND (expires_at>?3 OR (NOT EXISTS(SELECT 1 FROM iumrah_client_session_bindings WHERE token_hash=?1) AND token_hash=(SELECT token_hash FROM iumrah_client_session_bindings WHERE pilgrim_id=?2 AND device_id=(SELECT id FROM iumrah_client_devices WHERE pilgrim_id=?2 AND installation_id=?4 AND secret_hash=?5 AND revoked_at IS NULL) ORDER BY last_seen_at DESC,session_id LIMIT 1))) AND token_hash IN(SELECT token_hash FROM iumrah_client_session_bindings WHERE pilgrim_id=?2 AND device_id=(SELECT id FROM iumrah_client_devices WHERE pilgrim_id=?2 AND installation_id=?4 AND secret_hash=?5 AND revoked_at IS NULL)) AND (EXISTS(SELECT 1 FROM iumrah_account_sessions s WHERE s.token_hash=?1 AND s.pilgrim_id=?2 AND s.revoked_at IS NULL AND s.expires_at>?3) AND NOT EXISTS(SELECT 1 FROM iumrah_client_devices x WHERE x.pilgrim_id=?2 AND x.installation_id=?4 AND x.secret_hash<>?5) AND NOT EXISTS(SELECT 1 FROM iumrah_client_session_bindings b WHERE b.token_hash=?1 AND (b.pilgrim_id<>?2 OR (b.device_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM iumrah_client_devices x WHERE x.id=b.device_id AND x.pilgrim_id=?2 AND x.installation_id=?4 AND x.secret_hash=?5))))) AND (SELECT id FROM iumrah_client_devices WHERE pilgrim_id=?2 AND installation_id=?4 AND secret_hash=?5 AND revoked_at IS NULL) IS NOT NULL";
pub const UPDATE_CURRENT: &str = "UPDATE iumrah_client_session_bindings SET device_id=(SELECT id FROM iumrah_client_devices WHERE pilgrim_id=?2 AND installation_id=?4 AND secret_hash=?5 AND revoked_at IS NULL),last_seen_at=?3,last_city=?6,last_region=?7,last_country=?8 WHERE token_hash=?1 AND pilgrim_id=?2 AND (EXISTS(SELECT 1 FROM iumrah_account_sessions s WHERE s.token_hash=?1 AND s.pilgrim_id=?2 AND s.revoked_at IS NULL AND s.expires_at>?3) AND NOT EXISTS(SELECT 1 FROM iumrah_client_devices x WHERE x.pilgrim_id=?2 AND x.installation_id=?4 AND x.secret_hash<>?5) AND NOT EXISTS(SELECT 1 FROM iumrah_client_session_bindings b WHERE b.token_hash=?1 AND (b.pilgrim_id<>?2 OR (b.device_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM iumrah_client_devices x WHERE x.id=b.device_id AND x.pilgrim_id=?2 AND x.installation_id=?4 AND x.secret_hash=?5))))) AND (SELECT id FROM iumrah_client_devices WHERE pilgrim_id=?2 AND installation_id=?4 AND secret_hash=?5 AND revoked_at IS NULL) IS NOT NULL";
pub const ROTATE_EXISTING: &str = "UPDATE iumrah_client_session_bindings SET token_hash=?1,last_seen_at=?3,last_city=?6,last_region=?7,last_country=?8 WHERE session_id=(SELECT session_id FROM iumrah_client_session_bindings WHERE pilgrim_id=?2 AND device_id=(SELECT id FROM iumrah_client_devices WHERE pilgrim_id=?2 AND installation_id=?4 AND secret_hash=?5 AND revoked_at IS NULL) ORDER BY last_seen_at DESC,session_id LIMIT 1) AND NOT EXISTS(SELECT 1 FROM iumrah_client_session_bindings WHERE token_hash=?1) AND (EXISTS(SELECT 1 FROM iumrah_account_sessions s WHERE s.token_hash=?1 AND s.pilgrim_id=?2 AND s.revoked_at IS NULL AND s.expires_at>?3) AND NOT EXISTS(SELECT 1 FROM iumrah_client_devices x WHERE x.pilgrim_id=?2 AND x.installation_id=?4 AND x.secret_hash<>?5) AND NOT EXISTS(SELECT 1 FROM iumrah_client_session_bindings b WHERE b.token_hash=?1 AND (b.pilgrim_id<>?2 OR (b.device_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM iumrah_client_devices x WHERE x.id=b.device_id AND x.pilgrim_id=?2 AND x.installation_id=?4 AND x.secret_hash=?5))))) AND (SELECT id FROM iumrah_client_devices WHERE pilgrim_id=?2 AND installation_id=?4 AND secret_hash=?5 AND revoked_at IS NULL) IS NOT NULL";
pub const CREATE_BINDING: &str = "INSERT INTO iumrah_client_session_bindings(session_id,token_hash,pilgrim_id,device_id,created_at,last_seen_at,last_city,last_region,last_country) SELECT ?9,?1,?2,(SELECT id FROM iumrah_client_devices WHERE pilgrim_id=?2 AND installation_id=?4 AND secret_hash=?5 AND revoked_at IS NULL),?3,?3,?6,?7,?8 WHERE NOT EXISTS(SELECT 1 FROM iumrah_client_session_bindings WHERE token_hash=?1) AND (EXISTS(SELECT 1 FROM iumrah_account_sessions s WHERE s.token_hash=?1 AND s.pilgrim_id=?2 AND s.revoked_at IS NULL AND s.expires_at>?3) AND NOT EXISTS(SELECT 1 FROM iumrah_client_devices x WHERE x.pilgrim_id=?2 AND x.installation_id=?4 AND x.secret_hash<>?5) AND NOT EXISTS(SELECT 1 FROM iumrah_client_session_bindings b WHERE b.token_hash=?1 AND (b.pilgrim_id<>?2 OR (b.device_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM iumrah_client_devices x WHERE x.id=b.device_id AND x.pilgrim_id=?2 AND x.installation_id=?4 AND x.secret_hash=?5))))) AND (SELECT id FROM iumrah_client_devices WHERE pilgrim_id=?2 AND installation_id=?4 AND secret_hash=?5 AND revoked_at IS NULL) IS NOT NULL";
pub const REGISTRATION_ERROR: &str = "SELECT CASE WHEN NOT EXISTS(SELECT 1 FROM iumrah_account_sessions WHERE token_hash=?1 AND pilgrim_id=?2 AND revoked_at IS NULL AND expires_at>?3) THEN 'ACCOUNT_SESSION_INVALID' WHEN EXISTS(SELECT 1 FROM iumrah_client_devices WHERE pilgrim_id=?2 AND installation_id=?4 AND secret_hash<>?5) THEN 'DEVICE_ID_CONFLICT' ELSE 'SESSION_ALREADY_BOUND' END AS error";
pub const REGISTRATION_FINISH: &str = "SELECT b.session_id FROM iumrah_client_session_bindings b WHERE b.token_hash=?1 AND b.pilgrim_id=?2 AND b.device_id=(SELECT id FROM iumrah_client_devices WHERE pilgrim_id=?2 AND installation_id=?4 AND secret_hash=?5 AND revoked_at IS NULL) AND (EXISTS(SELECT 1 FROM iumrah_account_sessions s WHERE s.token_hash=?1 AND s.pilgrim_id=?2 AND s.revoked_at IS NULL AND s.expires_at>?3) AND NOT EXISTS(SELECT 1 FROM iumrah_client_devices x WHERE x.pilgrim_id=?2 AND x.installation_id=?4 AND x.secret_hash<>?5) AND NOT EXISTS(SELECT 1 FROM iumrah_client_session_bindings b WHERE b.token_hash=?1 AND (b.pilgrim_id<>?2 OR (b.device_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM iumrah_client_devices x WHERE x.id=b.device_id AND x.pilgrim_id=?2 AND x.installation_id=?4 AND x.secret_hash=?5))))) AND (SELECT id FROM iumrah_client_devices WHERE pilgrim_id=?2 AND installation_id=?4 AND secret_hash=?5 AND revoked_at IS NULL) IS NOT NULL";

fn text(value: &str) -> JsValue { JsValue::from_str(value) }
fn err(status: u16, error: &str) -> Result<Response> {
    Ok(Response::from_json(&json!({"ok":false,"error":error}))?.with_status(status))
}
fn random(prefix: &str) -> Result<String> {
    random_token().map(|value| format!("{prefix}-{value}")).ok_or_else(|| worker::Error::RustError("entropy unavailable".into()))
}
fn location(value: Option<String>, max: usize) -> String {
    value.unwrap_or_default().trim().chars().take(max).collect()
}
pub fn is_path(path: &str) -> bool { path == "/api/package/client/account/security/register" }

pub async fn dispatch(mut req: Request, env: &Env) -> Result<Response> {
    if req.method().to_string() != "POST" {
        let mut response = err(405, "METHOD_NOT_ALLOWED")?;
        response.headers_mut().set("allow", "POST")?;
        return Ok(response);
    }
    if env.var("KEPLER_IDENTITY_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref() != Some("local-fixtures-v1") {
        return err(503, "IDENTITY_PREVIEW_DISABLED");
    }
    let authorization = req.headers().get("authorization")?.unwrap_or_default();
    let Some(token) = bearer(&authorization) else { return err(401, "ACCOUNT_SESSION_REQUIRED"); };
    let hash = sha256_hex(token);
    let now = js_sys::Date::new_0().to_iso_string().as_string().ok_or_else(|| worker::Error::RustError("clock unavailable".into()))?;
    let storage = Storage::new(env);
    let Some(owner) = storage.account(&hash, &now).await? else { return err(401, "ACCOUNT_SESSION_INVALID"); };
    if req.headers().get("content-length")?.and_then(|v|v.parse::<usize>().ok()).is_some_and(|n|n>16384) { return err(413, "REQUEST_TOO_LARGE"); }
    let bytes = req.bytes().await?;
    if bytes.len()>16384 { return err(413, "REQUEST_TOO_LARGE"); }
    let body = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
    let Some(device) = serde_json::from_value::<LoginDevice>(body["device"].clone()).ok().and_then(LoginDevice::normalize) else { return err(400, "INVALID_DEVICE_CREDENTIALS"); };
    // Cloudflare edge metadata, never caller supplied headers or JSON.
    let city = location(req.cf().and_then(|cf|cf.city()),100);
    let region = location(req.cf().and_then(|cf|cf.region()),120);
    let country = location(req.cf().and_then(|cf|cf.country()),8);
    let now = js_sys::Date::new_0().to_iso_string().as_string().ok_or_else(|| worker::Error::RustError("clock unavailable".into()))?;
    let digest = sha256_hex(&device.secret);
    let common = vec![text(&hash),JsValue::from_f64(owner.id as f64),text(&now),text(&device.installation_id),text(&digest)];
    let mut register = common.clone();
    register.extend([text(&random("device")?),text(&device.name),text(&device.model),text(&device.platform),text(&device.os_version),text(&device.app_version),text(&device.locale),text(&city),text(&region),text(&country)]);
    let mut binding = common.clone();
    binding.extend([text(&city),text(&region),text(&country)]);
    let mut create = binding.clone();
    create.push(text(&random("session")?));
    let db = storage.hotels()?;
    let results = db.batch(vec![
        db.prepare(REGISTER_DEVICE).bind(&register)?,
        db.prepare(RETIRE_DUPLICATES).bind(&common)?,
        db.prepare(UPDATE_CURRENT).bind(&binding)?,
        db.prepare(ROTATE_EXISTING).bind(&binding)?,
        db.prepare(CREATE_BINDING).bind(&create)?,
        db.prepare(REGISTRATION_FINISH).bind(&common)?,
    ]).await?;
    let success = results.first().ok_or_else(||worker::Error::RustError("missing transaction result".into()))?.results::<Value>()?.len()==1;
    if !success {
        let reason = db.prepare(REGISTRATION_ERROR).bind(&common)?.first::<Value>(None).await?.unwrap_or(Value::Null);
        return match reason["error"].as_str() {
            Some("ACCOUNT_SESSION_INVALID") => err(401,"ACCOUNT_SESSION_INVALID"),
            Some("DEVICE_ID_CONFLICT") => err(403,"DEVICE_ID_CONFLICT"),
            _ => err(409,"SESSION_ALREADY_BOUND"),
        };
    }
    if results.last().ok_or_else(||worker::Error::RustError("missing transaction result".into()))?.results::<Value>()?.len()!=1 {
        return err(503,"ACCOUNT_SECURITY_UNAVAILABLE");
    }
    crate::security_http::overview_with_device(&req,env,&device.installation_id,&device.secret).await
}
