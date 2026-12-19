//! Original superadmin cookie login, including recovered credential versions.
//! Only the isolated Stage 06 fixture environment may issue sessions.
use kepler_identity::{contact::normalize_email,create_staff_token,recovered_staff_password_digest,secret_eq,staff_equal,STAFF_COOKIE};
use serde::Deserialize;
use serde_json::{json,Value};
use worker::{Env,Request,Response,Result};
const STATE:&str="SELECT credential_version,password_salt,password_hash FROM staff_recovery_state WHERE id=1";
#[derive(Deserialize,PartialEq,Eq)]struct State{credential_version:u64,password_salt:Option<String>,password_hash:Option<String>}
fn err(status:u16,error:&str)->Result<Response>{Ok(Response::from_json(&json!({"error":error}))?.with_status(status))}
pub(crate) fn setting(env:&Env,key:&str)->String{
 let raw=env.secret(key).ok().map(|v|v.to_string()).or_else(||env.var(key).ok().map(|v|v.to_string())).unwrap_or_default();
 let value=raw.trim();if value.len()>1&&((value.starts_with('"')&&value.ends_with('"'))||(value.starts_with('\'')&&value.ends_with('\''))){value[1..value.len()-1].trim().to_owned()}else{value.to_owned()}
}
fn slice(v:&str,max:usize)->String{let mut count=0;v.chars().take_while(|c|{count+=c.len_utf16();count<=max}).collect()}
pub async fn dispatch(mut req:Request,env:&Env)->Result<Response>{
 if req.method().to_string()!="POST"{let mut r=err(405,"METHOD_NOT_ALLOWED")?;r.headers_mut().set("allow","POST")?;return Ok(r);}
 if env.var("KEPLER_IDENTITY_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()!=Some("local-fixtures-v1"){return err(503,"IDENTITY_PREVIEW_DISABLED");}
 // Browser cookies must not be issued in response to a cross-origin login.
 if req.headers().get("sec-fetch-site")?.as_deref()==Some("cross-site")||req.headers().get("origin")?.is_some_and(|o|!req.url().is_ok_and(|u|u.origin().ascii_serialization()==o)){return err(403,"ORIGIN_NOT_ALLOWED");}
 if req.headers().get("content-length")?.and_then(|v|v.parse::<usize>().ok()).is_some_and(|n|n>16384){return err(413,"REQUEST_TOO_LARGE");}
 let bytes=req.bytes().await?;if bytes.len()>16384{return err(413,"REQUEST_TOO_LARGE");}let Ok(body)=serde_json::from_slice::<Value>(&bytes)else{return err(400,"INVALID_REQUEST")};
 let login=slice(body["login"].as_str().unwrap_or(""),254);let password=slice(body["password"].as_str().unwrap_or(""),256);if login.is_empty()||password.is_empty(){return err(400,"MISSING_CREDENTIALS");}
 let mut configured_login=setting(env,"IUMRAH_SUPERADMIN_LOGIN");if configured_login.is_empty(){configured_login="superadmin".into();}let configured_password=setting(env,"IUMRAH_SUPERADMIN_PASSWORD");let secret=setting(env,"IUMRAH_SESSION_SECRET");if configured_password.is_empty()||secret.is_empty(){return err(503,"AUTH_NOT_CONFIGURED");}
 let owner=normalize_email(&setting(env,"IUMRAH_ADMIN_RECOVERY_EMAIL")).filter(|v|!v.contains(',')&&!v.contains('<')&&!v.contains('>')).unwrap_or_default();
 let db=env.d1("BOOKINGS_DB")?;let state=db.prepare(STATE).first::<State>(None).await?;let version=state.as_ref().map_or(0,|s|s.credential_version);
 let normalized=login.trim().to_lowercase();let login_ok=staff_equal(&secret,"login",&normalized,&configured_login.trim().to_lowercase())||(!owner.is_empty()&&staff_equal(&secret,"login",&normalized,&owner));
 let password_ok=if version>0{state.as_ref().and_then(|v|v.password_salt.as_deref().zip(v.password_hash.as_deref())).is_some_and(|(salt,hash)|recovered_staff_password_digest(&password,salt,&secret).is_some_and(|actual|secret_eq(&actual,hash)))}else{staff_equal(&secret,"password",&password,&configured_password)};
 if !login_ok||!password_ok{worker::Delay::from(std::time::Duration::from_millis(420)).await;return err(401,"INVALID_CREDENTIALS");}
 // Reject a credential rotated during verification; session reads also check version.
 if db.prepare(STATE).first::<State>(None).await?!=state{return err(401,"INVALID_CREDENTIALS");}
 let token=create_staff_token(&configured_login,version,&secret,js_sys::Date::now() as u64).ok_or_else(||worker::Error::RustError("staff signing unavailable".into()))?;
 if crate::business_http::enabled(env){crate::business_http::issue(env,&token).await?;}
 let mut result=Response::from_json(&json!({"ok":true,"role":"superadmin","login":configured_login}))?;
 result.headers_mut().set("set-cookie",&format!("{STAFF_COOKIE}={token}; Path=/; Max-Age=604800; HttpOnly; Secure; SameSite=Lax"))?;Ok(result)
}
