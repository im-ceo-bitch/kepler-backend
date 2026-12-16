//! Cookie-facing account routes from core/app/api/account. Internal calls use
//! Rust handlers directly rather than forwarding credentials to the legacy host.
use kepler_identity::{cookie, ACCOUNT_COOKIE};
use serde_json::{json, Value};
use wasm_bindgen::JsValue;
use worker::{Env, Headers, Method, Request, RequestInit, Response, Result};

fn reply(status: u16, body: Value) -> Result<Response> {
    let mut response = Response::from_json(&body)?.with_status(status);
    response.headers_mut().set("cache-control", "no-store")?;
    Ok(response)
}
fn error(status: u16, code: &str) -> Result<Response> { reply(status, json!({"error":code})) }
fn truncate(value: &str, max: usize) -> String {
    let mut count = 0;
    value.chars().take_while(|c| { count += c.len_utf16(); count <= max }).collect()
}
fn id(value: &Value) -> String {
    let raw = match value { Value::String(s) => s.clone(), Value::Number(n) => n.to_string(), _ => String::new() };
    let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() { digits } else { format!("{digits:0>8}") }
}
fn normalized_account(value: &Value) -> Option<Value> {
    let account_id = id(&value["iumrahID"]);
    if account_id.is_empty() { return None; }
    let mut result = json!({"iumrahID":account_id});
    for field in ["displayName","firstName","lastName","phone","email","telegram","whatsapp"] { result[field] = json!(value[field].as_str().unwrap_or("")); }
    Some(result)
}
fn truthy(value: &Value) -> bool {
    match value { Value::Null => false, Value::Bool(b) => *b, Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0), Value::String(s) => !s.is_empty(), _ => true }
}
fn internal(req: &Request, path: &str, method: Method, body: Option<&Value>, token: Option<&str>) -> Result<Request> {
    let headers = Headers::new();
    headers.set("accept", "application/json")?;
    if body.is_some() { headers.set("content-type", "application/json")?; }
    if let Some(token) = token { headers.set("authorization", &format!("Bearer {token}"))?; }
    // Original web façade only forwarded the account token and JSON body. Do
    // not propagate untrusted device authorization headers or cookies.
    let mut init = RequestInit::new();
    init.with_method(method).with_headers(headers);
    if let Some(body) = body { init.with_body(Some(JsValue::from_str(&body.to_string()))); }
    Request::new_with_init(&format!("{}{}", req.url()?.origin().ascii_serialization(), path), &init)
}
pub fn is_path(path: &str) -> bool {
    matches!(path, "/api/account/dashboard" | "/api/account/login" | "/api/account/register/start" | "/api/account/register/confirm" | "/api/account/recovery/start" | "/api/account/recovery/confirm" | "/api/account/public-card" | "/api/account/apple/sign-in" | "/api/account/google/sign-in") || path.starts_with("/api/account/public/")
}
async fn payload(mut response: Response) -> Result<(u16, Value)> {
    let status = response.status_code();
    let value = response.json::<Value>().await.unwrap_or_else(|_| json!({"error":if (200..300).contains(&status) { "INVALID_UPSTREAM_RESPONSE" } else { "ACCOUNT_SERVICE_UNAVAILABLE" }}));
    Ok((status,value))
}
async fn session_cookie(upstream: Response) -> Result<Response> {
    let (status,value) = payload(upstream).await?;
    if !(200..300).contains(&status) { return reply(status,value); }
    let (Some(account),Some(token)) = (normalized_account(&value["account"]),value["session"]["token"].as_str().filter(|s|!s.is_empty() && s.bytes().all(|b|b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))) else { return error(502,"INVALID_ACCOUNT_RESPONSE"); };
    let mut response = reply(200,json!({"ok":true,"account":account}))?;
    response.headers_mut().set("set-cookie",&format!("{ACCOUNT_COOKIE}={token}; Path=/; Max-Age=7776000; HttpOnly; Secure; SameSite=Lax"))?;
    Ok(response)
}
pub async fn dispatch(mut req: Request, env: &Env) -> Result<Response> {
    let path=req.path();
    let get = path == "/api/account/dashboard" || path == "/api/account/public-card" || path.starts_with("/api/account/public/");
    let method = if get { Method::Get } else { Method::Post };
    if req.method()!=method { let mut r=error(405,"METHOD_NOT_ALLOWED")?; r.headers_mut().set("allow",if get {"GET"}else{"POST"})?; return Ok(r); }
    if env.var("KEPLER_IDENTITY_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()!=Some("local-fixtures-v1") { return error(503,"IDENTITY_PREVIEW_DISABLED"); }
    if !get && (req.headers().get("sec-fetch-site")?.as_deref()==Some("cross-site") || req.headers().get("origin")?.is_some_and(|o|!req.url().is_ok_and(|u|u.origin().ascii_serialization()==o))) {return error(403,"ORIGIN_NOT_ALLOWED");}
    if path=="/api/account/dashboard" {
        let Some(token)=cookie(&req.headers().get("cookie")?.unwrap_or_default(),ACCOUNT_COOKIE) else{return error(401,"UNAUTHORIZED")};
        return dashboard(&req,env,&token).await;
    }
    if path=="/api/account/public-card" {
        let Some(token)=cookie(&req.headers().get("cookie")?.unwrap_or_default(),ACCOUNT_COOKIE) else{return error(401,"UNAUTHORIZED")};
        let target=internal(&req,"/api/package/client/account/public-card",Method::Get,None,Some(&token))?;
        let (status,value)=payload(crate::account_links_http::dispatch(&target,env).await?).await?;
        return reply(status,value);
    }
    if let Some(raw)=path.strip_prefix("/api/account/public/") {
        let normalized=id(&json!(raw));
        let token=req.url()?.query_pairs().find(|(k,_)|k=="v").map(|(_,v)|v.trim().to_owned()).unwrap_or_default();
        if normalized.len()!=8 || !(20..=128).contains(&token.len()) || !token.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-'||b==b'_') { return error(401,"IDENTITY_LINK_REQUIRED"); }
        let target=internal(&req,&format!("/api/package/public/id/{normalized}?v={token}"),Method::Get,None,None)?;
        let mut response=crate::public_identity_http::dispatch(&target,env).await?;
        response.headers_mut().set("cache-control","no-store")?;
        return Ok(response);
    }
    if req.headers().get("content-length")?.and_then(|v|v.parse::<usize>().ok()).is_some_and(|n|n>32768) { return error(413,"REQUEST_TOO_LARGE"); }
    let bytes=req.bytes().await?; if bytes.len()>32768 {return error(413,"REQUEST_TOO_LARGE");}
    let mut body=serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
    let target=match path.as_str() {
        "/api/account/login"=>{
            if body.is_null(){return error(400,"INVALID_REQUEST");}
            let raw=truncate(body["identifier"].as_str().unwrap_or("").trim(),254); let digits:String=raw.chars().filter(char::is_ascii_digit).collect();
            let identifier=if matches!(digits.len(),6|8){id(&json!(digits))}else{raw.to_lowercase()};
            let password=truncate(body["password"].as_str().unwrap_or(""),256);
            if identifier.is_empty()||password.encode_utf16().count()<8||!truthy(&body["device"]){return error(400,"MISSING_CREDENTIALS");}
            body=json!({"identifier":identifier,"password":password,"device":body["device"]});
            "/api/package/client/account/login"
        },
        "/api/account/register/start"|"/api/account/recovery/start"=>{
            let email=truncate(body["email"].as_str().unwrap_or("").trim(),254);
            let locale=truncate(body["locale"].as_str().unwrap_or(""),24);
            if email.is_empty()||!email.contains('@'){return error(400,"EMAIL_INVALID");}
            body=json!({"email":email,"locale":locale});
            if path.ends_with("register/start"){"/api/package/client/account/register/email/start"}else{"/api/package/client/account/password/recovery/start"}
        },
        "/api/account/register/confirm"=>{if ["challengeID","code","password","device"].iter().any(|k|!truthy(&body[*k])){return error(400,"INVALID_REQUEST");} "/api/package/client/account/register/email/confirm"},
        "/api/account/recovery/confirm"=>{if ["challengeID","code","newPassword"].iter().any(|k|!truthy(&body[*k])){return error(400,"INVALID_REQUEST");} "/api/package/client/account/password/recovery/confirm"},
        "/api/account/apple/sign-in"|"/api/account/google/sign-in"=>{if ["identityToken","nonce","device"].iter().any(|k|!truthy(&body[*k])){return error(400,"INVALID_REQUEST");} if path.contains("apple"){"/api/package/client/account/apple/sign-in"}else{"/api/package/client/account/google/sign-in"}},
        _=>return error(404,"NOT_FOUND"),
    };
    let target_req=internal(&req,target,Method::Post,Some(&body),None)?;
    let upstream=if target.ends_with("/account/login"){crate::login::login(target_req,env).await?}else if target.contains("/register/"){crate::registration_http::dispatch(target_req,env).await?}else if target.contains("/recovery/"){crate::recovery_http::dispatch(target_req,env).await?}else{crate::oauth_http::dispatch(target_req,env).await?};
    if matches!(path.as_str(),"/api/account/login"|"/api/account/register/confirm"|"/api/account/apple/sign-in"|"/api/account/google/sign-in"){session_cookie(upstream).await}else{let (status,value)=payload(upstream).await?;reply(status,value)}
}

// Original web Dashboard loads the account and trip list in parallel, then at
// most twenty detail projections. A failed detail falls back to its list row;
// public-card failure is nonfatal. All calls remain in the Rust worker.
async fn dashboard(req:&Request,env:&Env,token:&str)->Result<Response>{
    let session_req=internal(req,"/api/catalog/hotels/client/account/session",Method::Get,None,Some(token))?;
    let trips_req=internal(req,"/api/catalog/hotels/client/trips",Method::Get,None,Some(token))?;
    let (session,trips)=futures_util::future::join(
        crate::identity_http::dispatch(kepler_identity::IdentityRoute::HotelSession,&session_req,env),
        crate::hotel_trip_http::dispatch(&trips_req,env),
    ).await;
    let session=match session{Ok(v)=>v,Err(_)=>return reply(503,json!({"ok":false,"error":"IDENTITY_UNAVAILABLE"}))};
    let (session_status,session)=payload(session).await?;
    if !(200..300).contains(&session_status){return reply(session_status,session);}
    let trips=match trips{Ok(v)=>v,Err(_)=>return reply(503,json!({"ok":false,"error":"IDENTITY_UNAVAILABLE"}))};
    let (trips_status,trips)=payload(trips).await?;
    if !(200..300).contains(&trips_status){return reply(trips_status,trips);}
    let Some(account)=normalized_account(&session["account"])else{return error(502,"INVALID_ACCOUNT_RESPONSE")};
    let rows=trips["trips"].as_array().map(|r|r.as_slice()).unwrap_or(&[]);
    let details=futures_util::future::join_all(rows.iter().take(20).map(|trip|async move{
        let fallback=||kepler_identity::legacy_hotel::dashboard_trip(&json!({"trip":trip}));
        let Some(id)=trip["bookingID"].as_str().filter(|v|!v.is_empty())else{return fallback()};
        let Some(encoded)=js_sys::encode_uri_component(id).as_string()else{return fallback()};
        let Ok(detail_req)=internal(req,&format!("/api/catalog/hotels/client/trips/{encoded}"),Method::Get,None,Some(token))else{return fallback()};
        let Ok(detail)=crate::hotel_trip_http::dispatch(&detail_req,env).await else{return fallback()};
        let Ok((status,value))=payload(detail).await else{return fallback()};
        if !(200..300).contains(&status){return fallback();}
        kepler_identity::legacy_hotel::dashboard_trip(&value)
    })).await;
    let card_req=internal(req,"/api/package/client/account/public-card",Method::Get,None,Some(token))?;
    let public_card=if let Ok(r)=crate::account_links_http::dispatch(&card_req,env).await{
        match payload(r).await{Ok((status,value)) if (200..300).contains(&status)=>value,_=>Value::Null}
    }else{Value::Null};
    reply(200,json!({"ok":true,"account":account,"trips":details,"publicCard":public_card}))
}
