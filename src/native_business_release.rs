//! Independently releasable native account/company scope. No global cutover or
//! provider/booking/staff fixture activation. All settings are deployment gates.
use kepler_identity::{bearer,device_credentials_valid,sha256_hex};
use serde_json::{json,Value};
use wasm_bindgen::{JsCast,JsValue};
use wasm_bindgen_futures::JsFuture;
use worker::{D1Database,Env,Request,Response,Result};
use crate::business_http::{fail,query};

pub fn live(env:&Env)->bool {
    env.var("KEPLER_BUSINESS_IDENTITY_MODE").is_ok_and(|v|v.to_string()=="live-v1")
        && ["KEPLER_IDENTITY_FIXTURE_MODE","KEPLER_BUSINESS_FIXTURE_MODE","KEPLER_BUSINESS_ONBOARDING_FIXTURE_MODE","KEPLER_GATEWAY"].iter().all(|k|env.var(k).is_err())
}
pub fn local(env:&Env)->bool {
    crate::business_http::enabled(env)
        && env.var("KEPLER_BUSINESS_ONBOARDING_FIXTURE_MODE").is_ok_and(|v|v.to_string()=="local-fixtures-v1")
        && env.var("KEPLER_BUSINESS_IDENTITY_MODE").is_err()
}
pub fn active(env:&Env)->bool {live(env)||local(env)}
pub fn email_registration(path:&str)->bool {
    matches!(path,"/api/package/client/account/register/email/start"|"/api/package/client/account/register/email/confirm"|"/api/business/v1/auth/register/start"|"/api/business/v1/auth/register/confirm")
}
/// Dedicated Business public auth API. The production router supplies only the
/// dedicated Business D1, not the client catalog/account database.
pub fn auth_path(path:&str)->bool { matches!(path,
    "/api/business/v1/auth/login"|"/api/business/v1/auth/register/start"|
    "/api/business/v1/auth/register/confirm"|"/api/business/v1/auth/recovery/start"|
    "/api/business/v1/auth/recovery/confirm"|"/api/business/v1/auth/logout") }
pub async fn auth(req:Request,env:&Env)->Result<Response>{
    if !active(env){return fail(503,"BUSINESS_IDENTITY_UNAVAILABLE");}
    if req.method().to_string()!="POST"{return fail(405,"METHOD_NOT_ALLOWED");}
    if !origin_allowed(&req)?{return fail(403,"ORIGIN_NOT_ALLOWED");}
    // Production refuses an accidentally misbound customer DB.
    if live(env) && query(&env.d1("HOTELS_DB")?,"SELECT realm FROM kb_identity_realm WHERE realm='business-v1'",&[])?.first::<Value>(None).await?.is_none(){return fail(503,"BUSINESS_IDENTITY_UNAVAILABLE");}
    match req.path().as_str(){
        "/api/business/v1/auth/login"=>crate::login::login(req,env).await,
        "/api/business/v1/auth/register/start"|"/api/business/v1/auth/register/confirm"=>crate::registration_http::dispatch(req,env).await,
        "/api/business/v1/auth/recovery/start"|"/api/business/v1/auth/recovery/confirm"=>crate::recovery_http::dispatch(req,env).await,
        "/api/business/v1/auth/logout"=>session(&req,env,true).await,
        _=>fail(404,"NOT_FOUND")
    }
}
pub fn origin_allowed(req:&Request)->Result<bool> {
    if req.headers().get("sec-fetch-site")?.as_deref()==Some("cross-site"){return Ok(false);}
    Ok(req.headers().get("origin")?.is_none_or(|origin|req.url().is_ok_and(|u|u.origin().ascii_serialization()==origin)))
}
pub fn credentials(req:&Request)->Result<Option<(String,String)>> {
    let auth=req.headers().get("authorization")?.unwrap_or_default();
    let Some(raw)=bearer(&auth)else{return Ok(None)};
    let installation=req.headers().get("x-iumrah-device-id")?.unwrap_or_default();
    let secret=req.headers().get("x-iumrah-device-secret")?.unwrap_or_default();
    if !device_credentials_valid(&installation,&secret){return Ok(None);}
    Ok(Some((sha256_hex(raw),format!("{installation}:{}",sha256_hex(&secret)))))
}

pub const RATE:&str="INSERT INTO kb_native_auth_rate(key,window_s,hits) VALUES(?1,unixepoch(),1) ON CONFLICT(key) DO UPDATE SET hits=CASE WHEN window_s<=unixepoch()-900 THEN 1 ELSE hits+1 END,window_s=CASE WHEN window_s<=unixepoch()-900 THEN unixepoch() ELSE window_s END RETURNING hits";
pub const RATE_CLEAN:&str="DELETE FROM kb_native_auth_rate WHERE key IN (SELECT key FROM kb_native_auth_rate WHERE window_s<=unixepoch()-1800 ORDER BY window_s LIMIT 128)";
async fn bucket(db:&D1Database,key:&str,max:u64)->Result<bool>{
    let row=query(db,RATE,&[key])?.first::<Value>(None).await?;
    Ok(row.and_then(|r|r["hits"].as_u64()).is_some_and(|hits|hits<=max))
}
/// Admission before any expensive password/OTP operation. Store digests, not
/// email/IP, and retire old buckets incrementally. Global IP budget is separate
/// from account/challenge budget. Never trust a caller-supplied forwarding header.
pub async fn admit(db:&D1Database,req:&Request,scope:&str,subject:&str)->Result<bool>{
    query(db,RATE_CLEAN,&[])?.run().await?;
    let ip=req.headers().get("cf-connecting-ip")?.unwrap_or_default();
    if !ip.is_empty() && !bucket(db,&sha256_hex(&format!("native-ip:{ip}")),60).await? {return Ok(false);}
    bucket(db,&sha256_hex(&format!("native-{scope}:{}",subject.trim().to_lowercase())),15).await
}

// Native WebCrypto offloads the existing PBKDF2-SHA256 parameters from WASM CPU.
// The canonical format is base64url without padding, identical to identity crate.
fn s(v:&str)->JsValue{JsValue::from_str(v)}
fn prop(o:&JsValue,k:&str)->std::result::Result<JsValue,JsValue>{js_sys::Reflect::get(o,&s(k))}
async fn call(o:&JsValue,k:&str,args:&[JsValue])->std::result::Result<JsValue,JsValue>{
    let f=prop(o,k)?.dyn_into::<js_sys::Function>()?;
    let a=js_sys::Array::new();for v in args{a.push(v);}
    JsFuture::from(f.apply(o,&a)?.dyn_into::<js_sys::Promise>()?).await
}
async fn derive(value:&str,salt:&str,iterations:u32)->std::result::Result<String,JsValue>{
    let crypto=prop(&js_sys::global().into(),"crypto")?;
    let subtle=prop(&crypto,"subtle")?;
    let usage=js_sys::Array::new();usage.push(&s("deriveBits"));
    let input:JsValue=js_sys::Uint8Array::from(value.as_bytes()).into();
    let key=call(&subtle,"importKey",&[s("raw"),input,s("PBKDF2"),JsValue::FALSE,usage.into()]).await?;
    let params:JsValue=js_sys::Object::new().into();
    js_sys::Reflect::set(&params,&s("name"),&s("PBKDF2"))?;
    js_sys::Reflect::set(&params,&s("hash"),&s("SHA-256"))?;
    js_sys::Reflect::set(&params,&s("salt"),&js_sys::Uint8Array::from(salt.as_bytes()).into())?;
    js_sys::Reflect::set(&params,&s("iterations"),&JsValue::from_f64(f64::from(iterations)))?;
    let bits=call(&subtle,"deriveBits",&[params,key,JsValue::from_f64(256.0)]).await?;
    let bytes=js_sys::Uint8Array::new(&bits).to_vec();
    if bytes.len()!=32{return Err(JsValue::NULL);}
    Ok(kepler_identity::encode_digest(&bytes))
}
pub async fn password(env:&Env,value:&str,salt:&str,iterations:u32)->Option<String>{
    if !(8..=128).contains(&value.encode_utf16().count()) || salt.is_empty()||salt.len()>256||iterations==0||iterations>kepler_identity::MAX_PASSWORD_ITERATIONS{return None;}
    if active(env){derive(value,salt,iterations).await.ok()}else{kepler_identity::legacy_password_digest(value,salt,iterations)}
}
pub async fn otp(env:&Env,code:&str,salt:&str,iterations:u32)->Option<String>{
    if code.len()!=6||!code.bytes().all(|c|c.is_ascii_digit())||salt.is_empty()||salt.len()>256||iterations==0||iterations>kepler_identity::MAX_PASSWORD_ITERATIONS{return None;}
    if active(env){derive(code,salt,iterations).await.ok()}else{kepler_identity::otp_digest(code,salt,iterations)}
}

pub const SESSION:&str="SELECT s.pid FROM kb_native_session s WHERE s.hash=?1 AND s.device=?2 AND (s.locked_until IS NULL OR unixepoch(s.locked_until)<=unixepoch())";
pub const LOGOUT:&str="UPDATE iumrah_account_sessions SET revoked_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE token_hash=?1 AND EXISTS(SELECT 1 FROM kb_native_session WHERE hash=?1 AND device=?2) RETURNING pilgrim_id";
pub async fn session(req:&Request,env:&Env,logout:bool)->Result<Response>{
    if !origin_allowed(req)?{return fail(403,"ORIGIN_NOT_ALLOWED");}
    let Some((hash,device))=credentials(req)?else{return fail(401,"ACCOUNT_REQUIRED")};
    let db=env.d1("HOTELS_DB")?;
    if logout{
        if query(&db,LOGOUT,&[&hash,&device])?.first::<Value>(None).await?.is_none(){return fail(401,"ACCOUNT_REQUIRED");}
        return Response::from_json(&json!({"ok":true}));
    }
    if query(&db,SESSION,&[&hash,&device])?.first::<Value>(None).await?.is_none(){return fail(401,"ACCOUNT_REQUIRED");}
    let now=js_sys::Date::new_0().to_iso_string().as_string().unwrap_or_default();
    let Some(p)=crate::storage::Storage::new(env).account(&hash,&now).await?else{return fail(401,"ACCOUNT_REQUIRED")};
    Response::from_json(&json!({"ok":true,"account":p.profile(false)}))
}

/// Disclosure is configuration/schema readiness only, never delivery or full
/// backend cutover. No personal row is read, no email is sent by this probe.
pub async fn readiness(req:&Request,env:&Env)->Result<Response>{
    if req.method().to_string()!="GET"{return fail(405,"METHOD_NOT_ALLOWED");}
    if !active(env){return fail(503,"BUSINESS_PREVIEW_DISABLED");}
    let db=env.d1("HOTELS_DB")?;
    if live(env) && query(&db,"SELECT realm FROM kb_identity_realm WHERE realm='business-v1'",&[])?.first::<Value>(None).await?.is_none(){return fail(503,"BUSINESS_IDENTITY_UNAVAILABLE");}
    for sql in [
        "SELECT hash,device,until_s FROM kb_native_session LIMIT 0",
        "SELECT hash,uid,device,email,until_s FROM kb_native_actor LIMIT 0",
        "SELECT org,role,device FROM kb_native_access LIMIT 0",
        "SELECT id,verification FROM kb_native_org_status LIMIT 0",
        "SELECT key,window_s,hits FROM kb_native_auth_rate LIMIT 0",
        "SELECT org,kind,id,revision,payload FROM kb_planning LIMIT 0",
        "SELECT id,code_hash,expires_at,consumed_at FROM iumrah_client_email_challenges LIMIT 0"
    ]{query(&db,sql,&[])?.all().await?;}
    let provider=live(env)&&crate::contact_delivery::configured(env,false);
    Ok(Response::from_json(&json!({"ok":provider,"scope":"native-business-onboarding","mode":if live(env){"live-v1"}else{"local-fixtures-v1"},"schemaReady":true,"identityRealm":"business-v1","emailProviderConfigured":provider,"emailDeliveryVerified":false,"globalProductionReady":crate::PRODUCTION_READY}))?.with_status(if provider{200}else{503}))
}
