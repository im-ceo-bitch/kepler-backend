//! Legacy identity remains isolated; native package session/logout use the independent release scope.
use crate::storage::Storage;
use kepler_identity::{bearer, cookie, sha256_hex, staff_version_matches, verify_staff_token, IdentityRoute, ACCOUNT_COOKIE, STAFF_COOKIE};
use serde_json::{json, Value};
use worker::{Env, Request, Response, Result};

fn response(status: u16, body: Value) -> Result<Response> {
    Ok(Response::from_json(&body)?.with_status(status))
}
fn error(route: IdentityRoute, status: u16, code: &str) -> Result<Response> {
    let data = if route.is_web() {json!({"authenticated":false,"ok":false,"error":code})} else {json!({"ok":false,"error":code})};
    response(status,data)
}
fn clear_cookie(name: &str) -> Result<Response> {
    let mut r = response(200,json!({"ok":true}))?;
    r.headers_mut().set("set-cookie",&format!("{name}=; Path=/; Max-Age=0; HttpOnly; Secure; SameSite=Lax"))?;
    Ok(r)
}
fn same_origin(req: &Request) -> Result<bool> {
    // The web cookie routes accept absent Origin (native callers) or exact origin.
    let origin = req.headers().get("origin")?;
    if req.headers().get("sec-fetch-site")?.as_deref() == Some("cross-site") { return Ok(false); }
    Ok(origin.is_none_or(|o| req.url().is_ok_and(|u| u.origin().ascii_serialization() == o)))
}
pub async fn dispatch(route: IdentityRoute, req: &Request, env: &Env) -> Result<Response> {
    if req.method().to_string() != route.method() {
        let mut r = error(route,405,"METHOD_NOT_ALLOWED")?;
        r.headers_mut().set("allow",route.method())?;
        return Ok(r);
    }
    if crate::native_business_release::active(env)&&matches!(route,IdentityRoute::PackageSession|IdentityRoute::PackageLogout){
        return crate::native_business_release::session(req,env,route==IdentityRoute::PackageLogout).await;
    }
    if env.var("KEPLER_IDENTITY_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref() != Some("local-fixtures-v1") {
        return error(route,503,"IDENTITY_PREVIEW_DISABLED");
    }
    // Cookie-authenticated mutations have an Origin check; bearer mutations do not use cookies.
    if route.is_logout() && (route.is_web() || route == IdentityRoute::StaffLogout) && !same_origin(req)? {
        return error(route,403,"ORIGIN_NOT_ALLOWED");
    }
    let storage = Storage::new(env);
    let cookie_header = req.headers().get("cookie")?.unwrap_or_default();
    if route == IdentityRoute::StaffLogout {
        if let Some(token) = cookie(&cookie_header,STAFF_COOKIE) {
            crate::business_http::logout(env,&token).await?;
        }
        return clear_cookie(STAFF_COOKIE);
    }
    if route == IdentityRoute::StaffSession {
        let unauthorized = || response(401,json!({"authenticated":false}));
        let Some(token) = cookie(&cookie_header,STAFF_COOKIE) else { return unauthorized(); };
        let secret = env.secret("IUMRAH_SESSION_SECRET").ok().map(|v|v.to_string()).unwrap_or_default();
        let now = (js_sys::Date::now() / 1000.0) as u64;
        let Some(claims) = verify_staff_token(&token,&secret,now) else { return unauthorized(); };
        let Ok(version) = storage.staff_version().await else { return error(route,503,"IDENTITY_STORAGE_UNAVAILABLE"); };
        if !crate::business_http::active(env,&token).await? || !staff_version_matches(&claims,version) { return unauthorized(); }
        return response(200,json!({"authenticated":true,"user":{"login":claims.sub,"role":claims.role,"displayName":claims.display_name,"authenticatedAt":claims.authenticated_at}}));
    }
    let header = req.headers().get("authorization")?.unwrap_or_default();
    let token = if route.is_web() {cookie(&cookie_header,ACCOUNT_COOKIE).filter(|v|v.len()<=256)} else {bearer(&header).map(str::to_owned)};
    let Some(token) = token else {
        if route == IdentityRoute::WebLogout {return clear_cookie(ACCOUNT_COOKIE);}
        if route == IdentityRoute::WebSession {return response(401,json!({"authenticated":false}));}
        return error(route,401,route.required_error());
    };
    let hash = sha256_hex(&token);
    let now = js_sys::Date::new_0().to_iso_string().as_string().ok_or_else(||worker::Error::RustError("clock unavailable".into()))?;
    if route.is_logout() {
        match storage.logout(&hash,&now).await {
            Ok(true) => if route.is_web() {clear_cookie(ACCOUNT_COOKIE)} else {response(200,json!({"ok":true}))},
            Ok(false) => if route.is_web() {clear_cookie(ACCOUNT_COOKIE)} else {error(route,401,route.invalid_error())},
            Err(_) => error(route,503,"IDENTITY_STORAGE_UNAVAILABLE"),
        }
    } else {
        match storage.account(&hash,&now).await {
            Ok(Some(p)) => {
                let account = p.profile(route.hotel_alias());
                if route.is_web() {response(200,json!({"authenticated":true,"account":account}))} else {response(200,json!({"ok":true,"account":account}))}
            }
            Ok(None) => error(route,401,route.invalid_error()),
            Err(_) => error(route,503,"IDENTITY_STORAGE_UNAVAILABLE"),
        }
    }
}
