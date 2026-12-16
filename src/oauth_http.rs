//! Apple/Google identity routes. Public JWKS is fetched from the fixed legacy
//! provider URL, and RSA verification is performed by the Worker's WebCrypto.
//! No legacy server calls, unverified JWT acceptance, or production bypass.
use crate::{credential_http as proof, login, otp_login_http as otp, registration_http as reg, storage::Storage};
use kepler_identity::{bearer, contact::{challenge_salt, clean}, legacy_password_digest, oauth::{self, Provider, Identity, Parsed}, random_token, secret_eq, sha256_hex, LoginDevice, Pilgrim, MAX_PASSWORD_ITERATIONS};
use serde_json::{json, Value};
use std::{cell::RefCell, time::Duration};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use worker::{AbortController, D1Database, Delay, Env, Fetch, Headers, Method, Request, RequestInit, RequestRedirect, Response, Result};
use futures_util::future::{select, Either};

// @p@ is substituted only with the static Apple/Google enum, never request data.
pub const CONSUME: &str = "INSERT OR IGNORE INTO iumrah_client_@p@_assertions(token_hash,used_at) VALUES(?1,?2) RETURNING token_hash";
pub const PURGE: &str = "DELETE FROM iumrah_client_@p@_assertions WHERE used_at<?1";
pub const SUBJECT: &str = "SELECT pilgrim_id FROM iumrah_client_@p@_links WHERE @p@_subject=?1 LIMIT 1";
pub const ACCOUNT_SUBJECT: &str = "SELECT @p@_subject AS subject FROM iumrah_client_@p@_links WHERE pilgrim_id=?1 LIMIT 1";
pub const LINKED_ACCOUNT: &str = "SELECT a.pilgrim_id FROM iumrah_client_@p@_links l JOIN iumrah_accounts a ON a.pilgrim_id=l.pilgrim_id JOIN pilgrims p ON p.id=a.pilgrim_id WHERE l.@p@_subject=?1 LIMIT 1";
pub const EMAIL_ACCOUNT: &str = "SELECT a.pilgrim_id FROM iumrah_client_account_emails e JOIN iumrah_accounts a ON a.pilgrim_id=e.pilgrim_id JOIN pilgrims p ON p.id=a.pilgrim_id WHERE e.email_normalized=?1 LIMIT 1";
pub const EMAIL_OWNER: &str = "SELECT pilgrim_id FROM iumrah_client_account_emails WHERE email_normalized=?1 LIMIT 1";
pub const REUSE: &str = "SELECT p.id FROM pilgrims p WHERE LOWER(TRIM(COALESCE(p.email,'')))=?1 AND NOT EXISTS(SELECT 1 FROM iumrah_accounts a WHERE a.pilgrim_id=p.id) AND NOT EXISTS(SELECT 1 FROM iumrah_client_account_emails e WHERE e.pilgrim_id=p.id) AND NOT EXISTS(SELECT 1 FROM iumrah_client_apple_links a WHERE a.pilgrim_id=p.id) AND NOT EXISTS(SELECT 1 FROM iumrah_client_google_links g WHERE g.pilgrim_id=p.id) AND NOT EXISTS(SELECT 1 FROM iumrah_client_devices d WHERE d.pilgrim_id=p.id) AND NOT EXISTS(SELECT 1 FROM iumrah_account_sessions s WHERE s.pilgrim_id=p.id) ORDER BY p.id LIMIT 2";
pub const NEW_PILGRIM: &str = "INSERT INTO pilgrims(email,created_at,updated_at) VALUES(?1,?2,?2) RETURNING id";
pub const CLEANUP: &str = "DELETE FROM pilgrims WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM iumrah_accounts WHERE pilgrim_id=?1) AND NOT EXISTS(SELECT 1 FROM iumrah_client_account_emails WHERE pilgrim_id=?1) AND NOT EXISTS(SELECT 1 FROM iumrah_client_account_phones WHERE pilgrim_id=?1) AND NOT EXISTS(SELECT 1 FROM pilgrim_trips WHERE pilgrim_id=?1) AND NOT EXISTS(SELECT 1 FROM iumrah_client_apple_links WHERE pilgrim_id=?1) AND NOT EXISTS(SELECT 1 FROM iumrah_client_google_links WHERE pilgrim_id=?1) AND NOT EXISTS(SELECT 1 FROM iumrah_account_sessions WHERE pilgrim_id=?1) AND NOT EXISTS(SELECT 1 FROM iumrah_client_devices WHERE pilgrim_id=?1)";
// Only the verified provider subject or the matching verified email may be used
// to obtain a session. Recheck link, device secret and account status atomically.
pub const SIGN_GUARD: &str = "INSERT INTO iumrah_client_security_audit(id,pilgrim_id,event_type,created_at) SELECT ?1,p.id,?2,?3 FROM pilgrims p WHERE p.id=?4 AND NOT EXISTS(SELECT 1 FROM iumrah_client_devices WHERE pilgrim_id=p.id AND installation_id=?8 AND secret_hash<>?9) AND NOT EXISTS(SELECT 1 FROM iumrah_client_@p@_links WHERE @p@_subject=?5 AND pilgrim_id<>p.id) AND NOT EXISTS(SELECT 1 FROM iumrah_client_@p@_links WHERE pilgrim_id=p.id AND @p@_subject<>?5) AND ((?6=0 AND EXISTS(SELECT 1 FROM iumrah_accounts WHERE pilgrim_id=p.id) AND (EXISTS(SELECT 1 FROM iumrah_client_@p@_links WHERE pilgrim_id=p.id AND @p@_subject=?5) OR (?7<>'' AND EXISTS(SELECT 1 FROM iumrah_client_account_emails WHERE pilgrim_id=p.id AND email_normalized=?7 AND verified_at IS NOT NULL)))) OR (?6=1 AND ?7<>'' AND NOT EXISTS(SELECT 1 FROM iumrah_accounts WHERE pilgrim_id=p.id) AND NOT EXISTS(SELECT 1 FROM iumrah_client_account_emails WHERE pilgrim_id=p.id OR email_normalized=?7) AND NOT EXISTS(SELECT 1 FROM iumrah_client_apple_links WHERE pilgrim_id=p.id) AND NOT EXISTS(SELECT 1 FROM iumrah_client_google_links WHERE pilgrim_id=p.id) AND NOT EXISTS(SELECT 1 FROM iumrah_client_devices WHERE pilgrim_id=p.id) AND NOT EXISTS(SELECT 1 FROM iumrah_account_sessions WHERE pilgrim_id=p.id))) RETURNING id";
pub const LINK_GUARD: &str = "INSERT INTO iumrah_client_security_audit(id,pilgrim_id,event_type,actor_session_id,target_session_id,created_at) SELECT ?1,s.pilgrim_id,?2,b.session_id,b.session_id,?3 FROM iumrah_account_sessions s JOIN iumrah_client_session_bindings b ON b.token_hash=s.token_hash AND b.pilgrim_id=s.pilgrim_id JOIN iumrah_client_devices d ON d.id=b.device_id AND d.pilgrim_id=s.pilgrim_id WHERE s.pilgrim_id=?4 AND s.token_hash=?5 AND s.revoked_at IS NULL AND s.expires_at>?3 AND d.id=?6 AND d.secret_hash=?7 AND d.revoked_at IS NULL AND d.is_primary=1 AND NOT EXISTS(SELECT 1 FROM iumrah_client_@p@_links WHERE @p@_subject=?8 AND pilgrim_id<>s.pilgrim_id) AND NOT EXISTS(SELECT 1 FROM iumrah_client_@p@_links WHERE pilgrim_id=s.pilgrim_id AND @p@_subject<>?8) AND (?9='' OR NOT EXISTS(SELECT 1 FROM iumrah_client_account_emails WHERE email_normalized=?9 AND pilgrim_id<>s.pilgrim_id)) RETURNING id";
pub const REAUTH_GUARD: &str = "INSERT INTO iumrah_client_security_audit(id,pilgrim_id,event_type,actor_session_id,created_at) SELECT ?1,s.pilgrim_id,?2,b.session_id,?3 FROM iumrah_account_sessions s JOIN iumrah_client_session_bindings b ON b.token_hash=s.token_hash AND b.pilgrim_id=s.pilgrim_id JOIN iumrah_client_devices d ON d.id=b.device_id AND d.pilgrim_id=s.pilgrim_id WHERE s.pilgrim_id=?4 AND s.token_hash=?5 AND s.revoked_at IS NULL AND s.expires_at>?3 AND d.id=?6 AND d.secret_hash=?7 AND d.revoked_at IS NULL AND EXISTS(SELECT 1 FROM iumrah_client_@p@_links WHERE @p@_subject=?8 AND pilgrim_id=s.pilgrim_id) RETURNING id";
pub const WRITE_LINK: &str = "INSERT INTO iumrah_client_@p@_links(@p@_subject,pilgrim_id,linked_at,last_used_at) SELECT ?1,?2,?3,?3 WHERE EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?4 AND pilgrim_id=?2) ON CONFLICT(@p@_subject) DO UPDATE SET last_used_at=excluded.last_used_at WHERE iumrah_client_@p@_links.pilgrim_id=excluded.pilgrim_id";
pub const ADD_EMAIL: &str = "INSERT INTO iumrah_client_account_emails(pilgrim_id,email_normalized,email_display,verified_at,updated_at) SELECT ?1,?2,?2,?3,?3 WHERE EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?4 AND pilgrim_id=?1) AND NOT EXISTS(SELECT 1 FROM iumrah_client_account_emails WHERE pilgrim_id=?1 OR email_normalized=?2)";
pub const EMAIL_PROFILE: &str = "UPDATE pilgrims SET email=?2,updated_at=?3 WHERE id=?1 AND EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?4 AND pilgrim_id=?1) AND EXISTS(SELECT 1 FROM iumrah_client_account_emails WHERE pilgrim_id=?1 AND email_normalized=?2 AND verified_at=?3)";
pub const EMAIL_CHALLENGES: &str = "UPDATE iumrah_client_email_challenges SET consumed_at=?3 WHERE pilgrim_id=?1 AND purpose='verify_email' AND consumed_at IS NULL AND EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?4 AND pilgrim_id=?1) AND EXISTS(SELECT 1 FROM iumrah_client_account_emails WHERE pilgrim_id=?1 AND email_normalized=?2 AND verified_at=?3)";
pub const NEW_ACCOUNT: &str = "INSERT INTO iumrah_accounts(pilgrim_id,password_salt,password_hash,password_iterations,activated_at,password_updated_at) SELECT ?1,?2,?3,100000,?4,?4 WHERE EXISTS(SELECT 1 FROM iumrah_client_security_audit WHERE id=?5 AND pilgrim_id=?1)";
pub const SIGN_PRIMARY: &str = "UPDATE iumrah_client_devices SET is_primary=1 WHERE pilgrim_id=?1 AND installation_id=?2 AND EXISTS(SELECT 1 FROM iumrah_account_sessions WHERE token_hash=?3 AND pilgrim_id=?1)";
pub const SIGN_AUDIT: &str = "UPDATE iumrah_client_security_audit SET actor_session_id=(SELECT session_id FROM iumrah_client_session_bindings WHERE token_hash=?1 AND pilgrim_id=?2),target_session_id=(SELECT session_id FROM iumrah_client_session_bindings WHERE token_hash=?1 AND pilgrim_id=?2) WHERE id=?3 AND pilgrim_id=?2 AND EXISTS(SELECT 1 FROM iumrah_client_session_bindings WHERE token_hash=?1 AND pilgrim_id=?2)";
pub const PROMOTION_AUDIT: &str = "INSERT INTO iumrah_client_security_audit(id,pilgrim_id,event_type,actor_session_id,target_session_id,created_at) SELECT ?1,pilgrim_id,?2,actor_session_id,actor_session_id,?3 FROM iumrah_client_security_audit WHERE id=?4 AND pilgrim_id=?5";
fn sql(statement: &str, provider: Provider) -> String { statement.replace("@p@", name(provider)) }
fn name(provider: Provider) -> &'static str { if provider==Provider::Apple {"apple"} else {"google"} }
fn s(v:&str)->JsValue{JsValue::from_str(v)} fn n(v:u64)->JsValue{JsValue::from_f64(v as f64)}
fn err(status:u16,code:&str)->Result<Response>{Ok(Response::from_json(&json!({"ok":false,"error":code}))?.with_status(status))}
fn perr(provider:Provider,status:u16,code:&str)->Result<Response>{err(status,&format!("{}_{code}",provider.prefix()))}
fn random()->Result<String>{random_token().ok_or_else(||worker::Error::RustError("entropy unavailable".into()))}
fn iso(ms:f64)->Result<String>{js_sys::Date::new(&JsValue::from_f64(ms)).to_iso_string().as_string().ok_or_else(||worker::Error::RustError("clock unavailable".into()))}
fn owner(v:Option<Value>)->Option<u64>{v.and_then(|v|v["pilgrim_id"].as_u64()).filter(|id|*id>0)}
fn valid_device(body:&Value)->Option<LoginDevice>{serde_json::from_value::<LoginDevice>(body["device"].clone()).ok().and_then(LoginDevice::normalize)}
fn accepted(result:&[worker::d1::D1Result])->Result<bool>{Ok(result.first().ok_or_else(||worker::Error::RustError("missing transaction result".into()))?.results::<Value>()?.len()==1)}

struct Cached { keys: Vec<Value>, expires: f64 }
thread_local! { static APPLE:RefCell<Option<Cached>>=const{RefCell::new(None)}; static GOOGLE:RefCell<Option<Cached>>=const{RefCell::new(None)}; }
async fn keys(provider:Provider,env:&Env,force:bool)->std::result::Result<Vec<Value>,()> {
    // Local smoke tests exercise real RSA signature verification with ephemeral
    // keys, not a verification bypass. Never accept fixture keys in production.
    if !crate::PRODUCTION_READY && env.var("KEPLER_OAUTH_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()==Some("local-fixtures-v1") && env.var("KEPLER_IDENTITY_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()==Some("local-fixtures-v1") {
        let raw=env.var("KEPLER_OAUTH_FIXTURE_JWKS").map_err(|_|())?.to_string();
        let value:Value=serde_json::from_str(&raw).map_err(|_|())?;
        return value[name(provider)]["keys"].as_array().filter(|v|!v.is_empty()&&v.len()<=64).cloned().ok_or(());
    }
    let cache=if provider==Provider::Apple{&APPLE}else{&GOOGLE};
    if !force { if let Some(keys)=cache.with(|c|c.borrow().as_ref().filter(|v|v.expires>js_sys::Date::now()).map(|v|v.keys.clone())) {return Ok(keys);} }
    let headers=Headers::new();headers.set("accept","application/json").map_err(|_|())?;
    let mut init=RequestInit::new();init.with_method(Method::Get).with_headers(headers).with_redirect(RequestRedirect::Error);
    let req=Request::new_with_init(provider.jwks_url(),&init).map_err(|_|())?;
    let controller=AbortController::default();let signal=controller.signal();
    let work=Box::pin(async{
        let mut response=Fetch::Request(req).send_with_signal(&signal).await.map_err(|_|())?;
        if !(200..300).contains(&response.status_code()){return Err(());}
        let cc=response.headers().get("cache-control").map_err(|_|())?.unwrap_or_default();
        let max_age=if provider==Provider::Apple{21600}else{cc.split(',').find_map(|v|v.trim().to_ascii_lowercase().strip_prefix("max-age=")?.parse::<u64>().ok()).unwrap_or(21600).clamp(60,86400)};
        if response.headers().get("content-length").map_err(|_|())?.and_then(|s|s.parse::<usize>().ok()).is_some_and(|n|n>262144){return Err(());}
        let body=response.bytes().await.map_err(|_|())?;if body.len()>262144{return Err(());}
        let value:Value=serde_json::from_slice(&body).map_err(|_|())?;
        let keys=value["keys"].as_array().filter(|v|!v.is_empty()&&v.len()<=64).ok_or(())?.clone();
        Ok((keys,max_age))
    });
    let outcome=match select(work,Box::pin(Delay::from(Duration::from_secs(8)))).await {
        Either::Left((result,_))=>result,
        Either::Right((_,pending))=>{controller.abort();drop(pending);Err(())}
    };
    let (keys,max_age)=outcome?;
    cache.with(|c|*c.borrow_mut()=Some(Cached{keys:keys.clone(),expires:js_sys::Date::now()+max_age as f64*1000.0}));
    Ok(keys)
}
fn prop(object:&JsValue,key:&str)->std::result::Result<JsValue,JsValue>{js_sys::Reflect::get(object,&s(key))}
async fn call(object:&JsValue,key:&str,args:&[JsValue])->std::result::Result<JsValue,JsValue>{
    let function=prop(object,key)?.dyn_into::<js_sys::Function>()?;
    let array=js_sys::Array::new();for arg in args{array.push(arg);}
    let promise=function.apply(object,&array)?.dyn_into::<js_sys::Promise>()?;
    JsFuture::from(promise).await
}
async fn verify_signature(parsed:&Parsed,key:&Value)->std::result::Result<bool,JsValue>{
    if key["kty"].as_str()!=Some("RSA") || key["n"].as_str().is_none() || key["e"].as_str().is_none(){return Ok(false);}
    let subtle=prop(&prop(&js_sys::global().into(),"crypto")?,"subtle")?;
    let jwk=js_sys::JSON::parse(&key.to_string())?;
    let algorithm=js_sys::JSON::parse(r#"{"name":"RSASSA-PKCS1-v1_5","hash":"SHA-256"}"#)?;
    let usages=js_sys::Array::new();usages.push(&s("verify"));
    let key=call(&subtle,"importKey",&[s("jwk"),jwk,algorithm,JsValue::FALSE,usages.into()]).await?;
    let signature=js_sys::Uint8Array::from(parsed.signature.as_slice());
    let message=js_sys::Uint8Array::from(parsed.signed.as_bytes());
    Ok(call(&subtle,"verify",&[s("RSASSA-PKCS1-v1_5"),key,signature.into(),message.into()]).await?.as_bool()==Some(true))
}
async fn verified(provider:Provider,env:&Env,body:&Value)->std::result::Result<(Parsed,Identity),(u16,&'static str)> {
    let config=|key|crate::staff_login_http::setting(env,key);
    let audiences=if provider==Provider::Apple{let bundle=config("APPLE_BUNDLE_ID");vec![if bundle.is_empty(){"com.iumrah.app".into()}else{bundle},config("APPLE_WEB_CLIENT_ID")]}else{let client=config("GOOGLE_SERVER_CLIENT_ID");if client.is_empty()||client.starts_with("__GOOGLE_"){return Err((503,"AUTH_NOT_CONFIGURED"));}vec![client]};
    let parsed=oauth::parse(body["identityToken"].as_str().unwrap_or(""),body["nonce"].as_str().unwrap_or("")).ok_or((401,"TOKEN_INVALID"))?;
    let mut key=keys(provider,env,false).await.map_err(|_|(503,"VERIFICATION_UNAVAILABLE"))?.into_iter().find(|v|v["kid"].as_str()==Some(parsed.kid.as_str()));
    if key.is_none(){key=keys(provider,env,true).await.map_err(|_|(503,"VERIFICATION_UNAVAILABLE"))?.into_iter().find(|v|v["kid"].as_str()==Some(parsed.kid.as_str()));}
    let key=key.ok_or((503,"SIGNING_KEY_NOT_FOUND"))?;
    let signature=verify_signature(&parsed,&key).await.map_err(|_|(401,"TOKEN_INVALID"))?;
    let identity=oauth::validate(&parsed,provider,&audiences,(js_sys::Date::now()/1000.0).floor(),signature).ok_or((401,"TOKEN_INVALID"))?;
    Ok((parsed,identity))
}
async fn consume(db:&D1Database,provider:Provider,parsed:&Parsed)->Result<bool>{
    let ms=js_sys::Date::now();let now=iso(ms)?;let cutoff=iso(ms-30.0*86400000.0)?;
    let result=db.batch(vec![db.prepare(sql(PURGE,provider)).bind(&[s(&cutoff)])?,db.prepare(sql(CONSUME,provider)).bind(&[s(&sha256_hex(&parsed.token)),s(&now)])?]).await?;
    Ok(result.last().ok_or_else(||worker::Error::RustError("missing assertion result".into()))?.results::<Value>()?.len()==1)
}
pub fn is_path(path:&str)->bool{matches!(path,"/api/package/client/account/apple/link"|"/api/package/client/account/apple/sign-in"|"/api/package/client/account/google/link"|"/api/package/client/account/google/sign-in"|"/api/package/client/account/security/authorize/apple"|"/api/package/client/account/security/authorize/google")}

async fn sign_in(req:&Request,body:&Value,db:&D1Database,provider:Provider,identity:&Identity)->Result<Response>{
    let Some(device)=valid_device(body) else{return err(400,"INVALID_DEVICE_CREDENTIALS")};
    let dh=sha256_hex(&device.secret);
    let email=identity.email.as_deref().filter(|_|identity.email_verified).unwrap_or("");
    let linked=owner(db.prepare(sql(LINKED_ACCOUNT,provider)).bind(&[s(&identity.subject)])?.first::<Value>(None).await?);
    let mut created=false; let mut allocated=false;
    let ms=js_sys::Date::now();let now=iso(ms)?;
    let pid=if let Some(pid)=linked{pid}else{
        if email.is_empty(){return perr(provider,409,"ACCOUNT_EMAIL_REQUIRED");}
        if let Some(pid)=owner(db.prepare(EMAIL_ACCOUNT).bind(&[s(email)])?.first::<Value>(None).await?){pid}else{
            // A linked email without an active account cannot be reassigned.
            if owner(db.prepare(EMAIL_OWNER).bind(&[s(email)])?.first::<Value>(None).await?).is_some(){return perr(provider,409,"EMAIL_CONNECTED_TO_ANOTHER_ACCOUNT");}
            created=true;let candidates=db.prepare(REUSE).bind(&[s(email)])?.all().await?.results::<Value>()?;
            if candidates.len()==1{candidates[0]["id"].as_u64().unwrap_or(0)}else{allocated=true;db.prepare(NEW_PILGRIM).bind(&[s(email),s(&now)])?.first::<Value>(None).await?.and_then(|v|v["id"].as_u64()).unwrap_or(0)}
        }
    };
    if pid==0{return perr(provider,503,"ACCOUNT_CREATION_FAILED");}
    // Detect legacy uniqueness conflicts before attempting the guarded batch.
    if owner(db.prepare(sql(SUBJECT,provider)).bind(&[s(&identity.subject)])?.first::<Value>(None).await?).is_some_and(|id|id!=pid){return perr(provider,409,"ID_CONNECTED_TO_ANOTHER_ACCOUNT");}
    if db.prepare(sql(ACCOUNT_SUBJECT,provider)).bind(&[n(pid)])?.first::<Value>(None).await?.is_some_and(|v|v["subject"].as_str()!=Some(identity.subject.as_str())){return perr(provider,409,"ID_ALREADY_CONNECTED");}
    if db.prepare(login::DEVICE).bind(&[n(pid),s(&device.installation_id)])?.first::<Value>(None).await?.is_some_and(|v|!secret_eq(v["secret_hash"].as_str().unwrap_or(""),&dh)){return err(403,"DEVICE_ID_CONFLICT");}
    let audit=format!("audit-{}",random()?);let event=format!("{}_{}",name(provider),if created{"account_created"}else{"sign_in"});
    let token=random()?;let th=sha256_hex(&token);let exp=iso(ms+90.0*86400000.0)?;let did=format!("device-{}",random()?);let sid=format!("session-{}",random()?);
    let mut batch=vec![db.prepare(sql(SIGN_GUARD,provider)).bind(&[s(&audit),s(&event),s(&now),n(pid),s(&identity.subject),n(created as u64),s(email),s(&device.installation_id),s(&dh)])?];
    if created{
        let salt=challenge_salt().ok_or_else(||worker::Error::RustError("entropy unavailable".into()))?;
        let inaccessible=format!("{}{}",random()?,random()?);
        let hash=legacy_password_digest(&inaccessible,&salt,MAX_PASSWORD_ITERATIONS).ok_or_else(||worker::Error::RustError("credential generation failed".into()))?;
        batch.extend([db.prepare(ADD_EMAIL).bind(&[n(pid),s(email),s(&now),s(&audit)])?,db.prepare(EMAIL_PROFILE).bind(&[n(pid),s(email),s(&now),s(&audit)])?,db.prepare(EMAIL_CHALLENGES).bind(&[n(pid),s(email),s(&now),s(&audit)])?,db.prepare(NEW_ACCOUNT).bind(&[n(pid),s(&salt),s(&hash),s(&now),s(&audit)])?]);
    }
    batch.extend([db.prepare(sql(WRITE_LINK,provider)).bind(&[s(&identity.subject),n(pid),s(&now),s(&audit)])?,db.prepare(reg::ISSUE).bind(&[s(&th),n(pid),s(&now),s(&exp),s(&audit)])?,db.prepare(login::UPSERT_DEVICE).bind(&[s(&did),n(pid),s(&device.installation_id),s(&dh),s(&device.name),s(&device.model),s(&device.platform),s(&device.os_version),s(&device.app_version),s(&device.locale),s(&now),s(&th)])?,db.prepare(login::RETIRE).bind(&[s(&now),n(pid),s(&th),s(&device.installation_id)])?,db.prepare(login::ROTATE).bind(&[s(&th),s(&now),n(pid),s(&device.installation_id)])?,db.prepare(login::BIND).bind(&[s(&sid),s(&th),n(pid),s(&now),s(&device.installation_id),s(&dh)])?]);
    if created {batch.push(db.prepare(SIGN_PRIMARY).bind(&[n(pid),s(&device.installation_id),s(&th)])?);}
    let city=clean(&req.cf().and_then(|cf|cf.city()).unwrap_or_default(),100);let region=clean(&req.cf().and_then(|cf|cf.region()).unwrap_or_default(),120);let country=clean(&req.cf().and_then(|cf|cf.country()).unwrap_or_default(),8);
    batch.extend([db.prepare(otp::DEVICE_LOCATION).bind(&[s(&city),s(&region),s(&country),n(pid),s(&th)])?,db.prepare(otp::SESSION_LOCATION).bind(&[s(&city),s(&region),s(&country),n(pid),s(&th)])?,db.prepare(otp::SUCCESS).bind(&[s(&now),n(pid),s(&th)])?,db.prepare(SIGN_AUDIT).bind(&[s(&th),n(pid),s(&audit)])?,db.prepare(login::FINISH).bind(&[s(&th),n(pid),s(&device.installation_id),s(&dh)])?]);
    let results=db.batch(batch).await;
    if allocated && results.as_ref().map_or(true,|r|!accepted(r).unwrap_or(false)){if let Ok(q)=db.prepare(CLEANUP).bind(&[n(pid)]){let _=q.run().await;}}
    let results=results?;
    if !accepted(&results)?{return perr(provider,409,"ACCOUNT_CREATION_FAILED");}
    let Some(profile)=results.last().ok_or_else(||worker::Error::RustError("missing session result".into()))?.results::<Pilgrim>()?.into_iter().next() else {return err(403,"DEVICE_AUTHENTICATION_FAILED");};
    if created{reg::referral(req,db,pid,&now).await?;}
    Response::from_json(&json!({"ok":true,"account":profile.profile(false),"session":{"token":token,"expiresAt":exp}}))
}

pub async fn dispatch(mut req:Request,env:&Env)->Result<Response>{
    let path=req.path();let provider=if path.contains("/apple") {Provider::Apple}else{Provider::Google};let signin=path.ends_with("/sign-in");let link=path.ends_with("/link");
    if req.method()!=Method::Post{let mut r=err(405,"METHOD_NOT_ALLOWED")?;r.headers_mut().set("allow","POST")?;return Ok(r);}
    if env.var("KEPLER_IDENTITY_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()!=Some("local-fixtures-v1"){return err(503,"IDENTITY_PREVIEW_DISABLED");}
    let storage=Storage::new(env);let now=iso(js_sys::Date::now())?;
    let auth=if signin{None}else{
        let header=req.headers().get("authorization")?.unwrap_or_default();let Some(token)=bearer(&header)else{return err(401,"ACCOUNT_SESSION_REQUIRED")};let th=sha256_hex(token);
        let Some(p)=storage.account(&th,&now).await? else{return err(401,"ACCOUNT_SESSION_INVALID")};
        let install=req.headers().get("x-iumrah-device-id")?.unwrap_or_default();let secret=req.headers().get("x-iumrah-device-secret")?.unwrap_or_default();
        if install.is_empty()||secret.is_empty(){return err(428,"DEVICE_REGISTRATION_REQUIRED");}
        let Some(device)=storage.authenticate_device(&th,p.id,&install,&secret,&now).await? else{return err(403,"DEVICE_AUTHENTICATION_FAILED")};
        if link&&!device.is_primary{return err(403,"PRIMARY_DEVICE_REQUIRED");}
        Some((p.id,th,sha256_hex(&secret),device))
    };
    if req.headers().get("content-length")?.and_then(|v|v.parse::<usize>().ok()).is_some_and(|v|v>32768){return err(413,"REQUEST_TOO_LARGE");}
    let bytes=req.bytes().await?;if bytes.len()>32768{return err(413,"REQUEST_TOO_LARGE");}let body=serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
    let (parsed,identity)=match verified(provider,env,&body).await{Ok(v)=>v,Err((status,code))=>return perr(provider,status,code)};
    let db=storage.hotels()?;
    if !consume(&db,provider,&parsed).await?{return perr(provider,409,"TOKEN_REPLAYED");}
    if signin{return sign_in(&req,&body,&db,provider,&identity).await;}
    let Some((pid,th,dh,device))=auth else{return err(403,"DEVICE_AUTHENTICATION_FAILED")};
    let now=iso(js_sys::Date::now())?;let audit=format!("audit-{}",random()?);
    if link{
        if owner(db.prepare(sql(SUBJECT,provider)).bind(&[s(&identity.subject)])?.first::<Value>(None).await?).is_some_and(|id|id!=pid){return perr(provider,409,"ID_CONNECTED_TO_ANOTHER_ACCOUNT");}
        if db.prepare(sql(ACCOUNT_SUBJECT,provider)).bind(&[n(pid)])?.first::<Value>(None).await?.is_some_and(|v|v["subject"].as_str()!=Some(identity.subject.as_str())){return perr(provider,409,"ID_ALREADY_CONNECTED");}
        let email=identity.email.as_deref().filter(|_|identity.email_verified).unwrap_or("");
        if !email.is_empty() && owner(db.prepare(EMAIL_OWNER).bind(&[s(email)])?.first::<Value>(None).await?).is_some_and(|id|id!=pid){return perr(provider,409,"EMAIL_CONNECTED_TO_ANOTHER_ACCOUNT");}
        let event=format!("{}_id_linked",name(provider));
        let mut batch=vec![db.prepare(sql(LINK_GUARD,provider)).bind(&[s(&audit),s(&event),s(&now),n(pid),s(&th),s(&device.device_id),s(&dh),s(&identity.subject),s(email)])?,db.prepare(sql(WRITE_LINK,provider)).bind(&[s(&identity.subject),n(pid),s(&now),s(&audit)])?];
        if !email.is_empty(){batch.extend([db.prepare(ADD_EMAIL).bind(&[n(pid),s(email),s(&now),s(&audit)])?,db.prepare(EMAIL_PROFILE).bind(&[n(pid),s(email),s(&now),s(&audit)])?,db.prepare(EMAIL_CHALLENGES).bind(&[n(pid),s(email),s(&now),s(&audit)])?]);}
        if !accepted(&db.batch(batch).await?)?{return err(403,"DEVICE_AUTHENTICATION_FAILED");}
        let mut result=json!({"ok":true,"iumrahID":format!("{pid:08}")});result[format!("{}Linked",name(provider)).as_str()]=json!(true);return Response::from_json(&result);
    }
    if owner(db.prepare(sql(SUBJECT,provider)).bind(&[s(&identity.subject)])?.first::<Value>(None).await?)!=Some(pid){return perr(provider,403,"REAUTH_MISMATCH");}
    let event=format!("contact_change_authorized_{}",name(provider));let promotion=format!("sensitive_reauth_{}",name(provider));let promotion_id=format!("audit-{}",random()?);
    let raw=random()?;let proof_id=format!("proof-{}",random()?);let expires=iso(js_sys::Date::now()+600000.0)?;
    let results=db.batch(vec![db.prepare(sql(REAUTH_GUARD,provider)).bind(&[s(&audit),s(&event),s(&now),n(pid),s(&th),s(&device.device_id),s(&dh),s(&identity.subject)])?,db.prepare(proof::DEMOTE).bind(&[n(pid),s(&device.device_id),s(&audit)])?,db.prepare(proof::PROMOTE).bind(&[n(pid),s(&device.device_id),s(&audit)])?,db.prepare(PROMOTION_AUDIT).bind(&[s(&promotion_id),s(&promotion),s(&now),s(&audit),n(pid)])?,db.prepare(proof::OLD_PROOF).bind(&[s(&now),n(pid),s(&device.session_id),s(&audit)])?,db.prepare(proof::ISSUE_PROOF).bind(&[s(&proof_id),s(&sha256_hex(&raw)),n(pid),s(&device.session_id),s(&now),s(&expires),s(&audit)])?]).await?;
    if !accepted(&results)?{return perr(provider,403,"REAUTH_MISMATCH");}
    let mut overview=crate::security_http::overview_after_mutation(&req,env).await?;if overview.status_code()!=200{return Ok(overview);}
    let value:Value=overview.json().await?;Response::from_json(&json!({"ok":true,"securityProof":raw,"proofExpiresAt":expires,"overview":value}))
}
