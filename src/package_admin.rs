//! Package administration shares the signed staff session contract, not the public API.
//! This profile has no login endpoint, customer traffic, or scheduled jobs.
use crate::client_booking_http::fail;
use worker::{Env, Request, Response, Result};

fn setting(env: &Env, key: &str) -> String {
    env.var(key).map(|v| v.to_string()).unwrap_or_default()
}
pub fn configured(env: &Env) -> bool {
    env.var("KEPLER_PACKAGE_ADMIN_MODE").is_ok()
}

pub fn live(env: &Env) -> bool {
    setting(env, "KEPLER_PACKAGE_ADMIN_MODE") == "rust-v1"
        && !crate::client_runtime::configured(env)
        && !crate::hotel_report::admin::configured(env)
        && env.var("KEPLER_BUSINESS_IDENTITY_MODE").is_err()
        && !crate::client_runtime::FIXTURES
            .iter()
            .any(|k| env.var(k).is_ok())
        && crate::staff_login_http::setting(env, "IUMRAH_SESSION_SECRET").len() >= 32
}

pub async fn dispatch(req: Request, env: &Env) -> Result<Response> {
    let url = req.url()?;
    let host = url.host_str().unwrap_or_default();
    if !live(env)
        || host.is_empty()
        || host != setting(env, "KEPLER_PACKAGE_ADMIN_HOST")
        || (url.scheme() != "https" && !matches!(host, "localhost" | "127.0.0.1" | "[::1]"))
    {
        return fail(503, "ADMIN_CONFIGURATION_INVALID");
    }
    let path = req.path();
    if path == "/__kepler/package-admin/health" && req.method() == worker::Method::Get {
        return Response::from_json(&serde_json::json!({"scope":"package-admin","ok":true}));
    }
    if !path.starts_with("/api/admin/package/") || path.contains("//") || path.contains("..") {
        return fail(404, "NOT_FOUND");
    }
    if req
        .headers()
        .get("sec-fetch-site")?
        .is_some_and(|s| s == "cross-site")
        || req
            .headers()
            .get("origin")?
            .is_some_and(|o| o != url.origin().ascii_serialization())
    {
        return fail(403, "ORIGIN_NOT_ALLOWED");
    }
    let verb = req.method().to_string();
    let answer = if path.starts_with("/api/admin/package/flights/") {
        let Some(actor) = crate::care_http::staff_actor(&req, env).await? else {
            return fail(401, "UNAUTHORIZED");
        };
        crate::flight_admin::dispatch(req, env, &actor).await
    } else if crate::care_http::is_path(&path) {
        crate::care_http::dispatch(req, env).await
    } else if crate::booking_control_http::is_path(&path, &verb) {
        crate::booking_control_http::dispatch(req, env).await
    } else {
        fail(404, "NOT_FOUND")
    };
    let mut response = answer?;
    response.headers_mut().set("cache-control", "no-store")?;
    response
        .headers_mut()
        .set("x-content-type-options", "nosniff")?;
    Ok(response)
}
