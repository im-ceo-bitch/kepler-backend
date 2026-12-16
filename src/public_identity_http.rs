//! Signed public iumrah ID resolver. No private booking data is returned.
use kepler_identity::{public_card,public_identity_signature,secret_eq};
use serde_json::{json,Value};
use wasm_bindgen::JsValue;
use worker::{Env,Method,Request,Response,Result};
pub const PILGRIM:&str="SELECT id,first_name,last_name,display_name FROM pilgrims WHERE id=?1 LIMIT 1";
pub const TRIPS:&str="SELECT booking_id,booking_number,status,start_date,end_date,updated_at FROM pilgrim_trips WHERE pilgrim_id=?1 ORDER BY updated_at DESC LIMIT 20";
pub const PAYLOAD:&str="SELECT payload_json FROM bookings WHERE id=?1 LIMIT 1";
fn err(status:u16,code:&str)->Result<Response>{let mut r=Response::from_json(&json!({"ok":false,"error":code}))?.with_status(status);r.headers_mut().set("referrer-policy","no-referrer")?;Ok(r)}
pub fn is_path(p:&str)->bool{p.starts_with("/api/package/public/id/")}
fn setting(env:&Env,key:&str)->Option<String>{env.secret(key).ok().map(|v|v.to_string()).or_else(||env.var(key).ok().map(|v|v.to_string()))}
pub async fn dispatch(req:&Request,env:&Env)->Result<Response>{
    if req.method()!=Method::Get{let mut r=err(405,"METHOD_NOT_ALLOWED")?;r.headers_mut().set("allow","GET")?;return Ok(r);}
    if env.var("KEPLER_IDENTITY_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()!=Some("local-fixtures-v1"){return err(503,"IDENTITY_PREVIEW_DISABLED");}
    let Ok(db)=env.d1("HOTELS_DB")else{return err(503,"HOTELS_DB_NOT_CONFIGURED");};
    let path=req.path();let raw=path.strip_prefix("/api/package/public/id/").unwrap_or("");if !(6..=8).contains(&raw.len())||!raw.bytes().all(|b|b.is_ascii_digit()){return err(404,"NOT_FOUND");}
    let id=raw.parse::<u64>().unwrap_or(0);if id==0{return err(404,"IDENTITY_NOT_FOUND");}
    let supplied=req.url()?.query_pairs().find(|(k,_)|k=="v").map(|(_,v)|v.into_owned()).unwrap_or_default();
    let material=setting(env,"PACKAGE_QUOTE_SEAL_KEY").or_else(||setting(env,"IGNAV_API_KEY")).unwrap_or_default();
    let Some(expected)=public_identity_signature(&material,id)else{return err(403,"IDENTITY_LINK_INVALID");};
    if !secret_eq(&supplied.trim().chars().take(100).collect::<String>(),&expected){return err(403,"IDENTITY_LINK_INVALID");}
    let arg=JsValue::from_f64(id as f64);
    let Some(p)=db.prepare(PILGRIM).bind(&[arg.clone()])?.first::<Value>(None).await?else{return err(404,"IDENTITY_NOT_FOUND");};
    let rows=db.prepare(TRIPS).bind(&[arg])?.all().await?.results::<Value>()?;
    let bookings=env.d1("BOOKINGS_DB").ok();
    let trips=futures_util::future::join_all(rows.into_iter().map(|row|{
        let bookings=&bookings;
        async move {
        let mut payload=Value::Null;
        if let (Some(bookings),Some(booking_id))=(bookings,row["booking_id"].as_str().filter(|s|!s.is_empty())){
            if let Ok(stmt)=bookings.prepare(PAYLOAD).bind(&[JsValue::from_str(booking_id)]){
                if let Ok(Some(source))=stmt.first::<Value>(None).await{payload=source["payload_json"].as_str().and_then(|s|serde_json::from_str(s).ok()).unwrap_or(Value::Null);}
            }
        }
        public_card::trip(&row,&payload)
        }
    })).await;
    let mut r=Response::from_json(&json!({"ok":true,"identity":public_card::identity(&p,id),"trips":trips}))?;r.headers_mut().set("referrer-policy","no-referrer")?;Ok(r)
}
