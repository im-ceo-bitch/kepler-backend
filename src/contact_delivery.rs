//! Original Resend and DevSMS request contracts; never log codes or provider bodies.
use kepler_identity::contact::{clean,email_copy};
use serde_json::{json,Value};
use wasm_bindgen::JsValue;
use worker::{Env,Fetch,Headers,Method,Request,RequestInit,RequestRedirect,Result};

pub fn configured(env: &Env, sms: bool) -> bool {
    let (name,limit) = if sms { ("DEVSMS_API_TOKEN",600) } else { ("RESEND_API_KEY",300) };
    env.secret(name).ok().is_some_and(|v| !clean(&v.to_string(),limit).is_empty())
}
async fn post(url: &str, key: &str, payload: Value, sms: bool) -> Result<Option<Value>> {
    let headers = Headers::new();
    headers.set("authorization", &format!("Bearer {key}"))?;
    headers.set("content-type", "application/json")?;
    if sms { headers.set("accept","application/json")?; }
    let mut init = RequestInit::new();
    init.with_method(Method::Post).with_headers(headers).with_redirect(RequestRedirect::Manual).with_body(Some(JsValue::from_str(&payload.to_string())));
    let request = Request::new_with_init(url, &init)?;
    let controller = worker::AbortController::default();
    let signal = controller.signal();
    let fetch = Fetch::Request(request);
    let work = Box::pin(async {
        let mut response = fetch.send_with_signal(&signal).await?;
        if !(200..300).contains(&response.status_code()) { return Ok(None); }
        if !sms { return Ok(Some(json!({}))); }
        let value: Value = response.json().await?;
        Ok((value["success"].as_bool() == Some(true)).then_some(value))
    });
    let timeout = Box::pin(worker::Delay::from(std::time::Duration::from_secs(8)));
    let outcome = match futures_util::future::select(work, timeout).await {
        futures_util::future::Either::Left((result,_)) => result,
        futures_util::future::Either::Right((_,pending)) => { controller.abort(); drop(pending); Ok(None) }
    };
    outcome
}
fn setting(env:&Env,name:&str,fallback:&str)->String {
    let value=env.var(name).ok().map(|v|clean(&v.to_string(),254)).unwrap_or_default();
    if value.is_empty(){fallback.to_owned()}else{value}
}
pub async fn email(env:&Env,to:&str,code:&str,locale:&str,reset:bool)->Result<bool>{
    let key=clean(&env.secret("RESEND_API_KEY")?.to_string(),300);
    if key.is_empty(){return Ok(false);}
    let mut copy=email_copy(code,reset,locale);
    if crate::native_business_release::live(env) {
        for field in ["subject","html"] {
            if let Some(value)=copy[field].as_str(){copy[field]=Value::String(value.replace("iumrah","iumrah Business"));}
        }
    }
    let payload=json!({"from":format!("iumrah <{}>",setting(env,"ACCOUNT_EMAIL_FROM","security@iumrah.app")),"to":[to],"reply_to":setting(env,"ACCOUNT_EMAIL_REPLY_TO","support@iumrah.app"),"subject":copy["subject"],"text":copy["text"],"html":copy["html"]});
    Ok(post("https://api.resend.com/emails",&key,payload,false).await?.is_some())
}
pub struct SmsDelivery {pub sms_id:Option<String>,pub request_id:Option<String>,pub status:String}
fn provider_text(value:&Value,max:usize)->Option<String>{
    let text=match value {Value::String(s)=>s.clone(),Value::Number(n)=>n.to_string(),Value::Bool(b)=>b.to_string(),_=>String::new()};
    let text=clean(&text,max);(!text.is_empty()).then_some(text)
}
pub async fn sms(env:&Env,phone:&str,code:&str)->Result<Option<SmsDelivery>>{
    sms_template(env,phone,code,1).await
}
/// The legacy booking activation requires DevSMS template 3, not the login template.
pub async fn sms_template(env:&Env,phone:&str,code:&str,template:u8)->Result<Option<SmsDelivery>>{
    let key=clean(&env.secret("DEVSMS_API_TOKEN")?.to_string(),600);
    if key.is_empty(){return Ok(None);}
    let payload=json!({"phone":phone.trim_start_matches('+'),"type":"universal_otp","template_type":template,"service_name":"iumrah","otp_code":code});
    Ok(post("https://devsms.uz/api/send_sms.php",&key,payload,true).await?.map(|value|SmsDelivery{
        sms_id:provider_text(&value["data"]["sms_id"],100),request_id:provider_text(&value["data"]["request_id"],160),status:provider_text(&value["data"]["status"],40).unwrap_or_else(||"sent".into())
    }))
}
