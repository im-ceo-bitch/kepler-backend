// Transactional notification adapters. No provider calls without an explicit approved rollout.
// Provider acceptance is NOT proof of delivery. Never log destinations, tokens or response bodies.
use serde_json::{json,Value};
use worker::{Env,Fetch,Headers,Method,Request,RequestInit,RequestRedirect,AbortController,Delay};
use futures_util::{future::{select,Either},StreamExt};
use std::time::Duration;
use wasm_bindgen::JsValue;
use crate::{active_sale_http::{t,valid_phone},sale_delivery::content::*};

pub fn settings(env:&Env)->Option<Value>{
 let v:Value=serde_json::from_str(&env.secret("KEPLER_CONNECT_CONFIG").ok()?.to_string()).ok()?;
 if v["mode"]!="ready-v1"||!v["orgs"].as_array()?.iter().all(|x|x.as_str().is_some_and(|s|!s.is_empty())){return None;}Some(v)
}
pub fn config(env:&Env,org:&str)->Option<Value>{
 let v=settings(env)?;
 v["orgs"].as_array()?.iter().any(|x|x.as_str()==Some(org)).then_some(v)
}
pub fn ready(env:&Env,org:&str)->bool{
 config(env,org).is_some_and(|cfg| ["sms","email","whatsapp","telegram"].iter().any(|ch|available(env,&cfg,ch)))
}
pub(crate) fn secret(env:&Env,key:&str)->Option<String>{let s=env.secret(key).ok()?.to_string();(!s.is_empty()&&s.len()<=1024&&s.bytes().all(|b|(33..=126).contains(&b))).then_some(s)}
fn setting(env:&Env,key:&str,fallback:&str)->String{env.var(key).ok().map(|x|x.to_string()).filter(|s|!s.is_empty()&&!s.contains('\r')&&!s.contains('\n')&&s.len()<=254).unwrap_or_else(||fallback.to_string())}
fn identifier(s:&str)->bool{!s.is_empty()&&s.len()<=160&&s.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_'|b'.'|b'='))}
fn digits(s:&str)->bool{!s.is_empty()&&s.len()<=32&&s.bytes().all(|b|b.is_ascii_digit())}
pub fn available(env:&Env,cfg:&Value,channel:&str)->bool{
 usable(env,cfg,channel,Topic::Invitation)
}
#[derive(Clone,Copy)]
pub enum Topic {Invitation,Document,Code}
impl Topic {
 fn template(self)->&'static str{match self{Self::Invitation=>"sms_template_id",Self::Document=>"document_sms_template_id",Self::Code=>"otp_sms_template_id"}}
}
fn wa_key(topic:Topic)->&'static str {
 if matches!(topic,Topic::Document){"whatsapp_document_template"}else{"whatsapp_template"}
}
pub(crate) fn telegram_secret(env:&Env)->Option<String>{
 secret(env,"KEPLER_CONNECT_TELEGRAM_SECRET").filter(|s|(32..=256).contains(&s.len())&&s.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_')))
}
fn bot_token(env:&Env)->Option<String>{
 secret(env,"KEPLER_CONNECT_TELEGRAM_TOKEN").filter(|s|s.split_once(':').is_some_and(|(id,key)|
 digits(id)&&!key.is_empty()&&key.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_'))))
}
pub fn usable(env:&Env,cfg:&Value,channel:&str,topic:Topic)->bool{
 match channel{
  "sms"=>secret(env,"DEVSMS_API_TOKEN").is_some()&&cfg[topic.template()].as_u64().is_some_and(|v|v>0),
  "email"=>secret(env,"RESEND_API_KEY").is_some(),
  "telegram" if !matches!(topic,Topic::Code)=>{
   let name=t(cfg,"telegram_bot");
   cfg["background"]==true && (5..=32).contains(&name.len()) && name.as_bytes()[0].is_ascii_alphabetic() && name.to_ascii_lowercase().ends_with("bot")
    && name.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_') && bot_token(env).is_some() && telegram_secret(env).is_some()
  },
  "whatsapp" if !matches!(topic,Topic::Code)=>secret(env,"KEPLER_CONNECT_WHATSAPP_TOKEN").is_some()&&digits(t(cfg,"whatsapp_phone_id"))&&identifier(t(cfg,wa_key(topic)))&&cfg["whatsapp_language"]=="ru",
  _=>false
 }
}

async fn call(url:&str,key:&str,body:Option<Value>,idempotency:Option<&str>)->Option<Reply>{
 let h=Headers::new();if !key.is_empty(){h.set("authorization",&format!("Bearer {key}")).ok()?;}h.set("accept","application/json").ok()?;
 // workerd supports manual redirect handling. Never forward secrets on a 3xx.
 let mut init=RequestInit::new();init.with_method(if body.is_some(){Method::Post}else{Method::Get}).with_redirect(RequestRedirect::Manual);
 if let Some(body)=body{h.set("content-type","application/json").ok()?;init.with_body(Some(JsValue::from_str(&body.to_string())));}
 if let Some(k)=idempotency{h.set("Idempotency-Key",k).ok()?;}
 init.with_headers(h);let req=Request::new_with_init(url,&init).ok()?;let abort=AbortController::default();let signal=abort.signal();
 let work=Box::pin(async move {let mut response=Fetch::Request(req).send_with_signal(&signal).await.ok()?;let status=response.status_code();if (300..400).contains(&status){return None;}
 let mut stream=Box::pin(response.stream().ok()?);let mut bytes=Vec::new();while let Some(chunk)=stream.next().await{let b=chunk.ok()?;if bytes.len()+b.len()>65536{return None;}bytes.extend_from_slice(&b);}
 let body=serde_json::from_slice::<Value>(&bytes).ok()?;Some(Reply{status,body})});
 let timeout=Box::pin(Delay::from(Duration::from_secs(6)));match select(work,timeout).await{Either::Left((r,_))=>r,Either::Right((_,pending))=>{abort.abort();drop(pending);None}}
}
fn provider_id(v:&Value)->Option<String>{let s=match v{Value::String(s)=>s.clone(),Value::Number(n)=>n.to_string(),_=>return None};(!s.is_empty()&&s.len()<=512&&s.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_'|b'.'|b'='|b'+'|b'/'))).then_some(s)}
pub struct Message<'a>{pub topic:Topic,pub subject:&'static str,pub text:&'a str}
pub async fn send(env:&Env,cfg:&Value,channel:&str,contact:&Value,msg:Message<'_>,attempt:&str)->Outcome{
 if !usable(env,cfg,channel,msg.topic){return outcome("blocked",String::new());}
 let phone=t(contact,"phone");
 let email=t(contact,"email");
 if match channel {
  "sms"|"whatsapp"=>!valid_phone(phone),
  "telegram"=>!contact["verifiedChat"].as_i64().is_some_and(|id|id>0),
  "email"=>kepler_identity::contact::normalize_email(email).as_deref()!=Some(email),
  _=>true,
 } {return outcome("failed",String::new());}
 match channel{
  "sms"=>{
   let Some(key)=secret(env,"DEVSMS_API_TOKEN")else{return unknown()};
   let mut body=json!({"phone":phone.trim_start_matches('+'),"message":msg.text,"template_id":cfg[msg.topic.template()]});
   if let Some(from)=cfg["sms_from"].as_str().filter(|v|!v.is_empty()&&v.len()<=11&&v.bytes().all(|b|b.is_ascii_alphanumeric())){body["from"]=json!(from);}
   call("https://devsms.uz/api/v1/sms",&key,Some(body),Some(attempt)).await.map(sms_result).unwrap_or_else(unknown)
  },
  "email"=>{
   let Some(key)=secret(env,"RESEND_API_KEY")else{return unknown()};
   let body=json!({"from":format!("iumrah <{}>",setting(env,"ACCOUNT_EMAIL_FROM","security@iumrah.app")),"to":[email],"reply_to":setting(env,"ACCOUNT_EMAIL_REPLY_TO","support@iumrah.app"),"subject":msg.subject,"text":msg.text});
   call("https://api.resend.com/emails",&key,Some(body),Some(attempt)).await.map(email_result).unwrap_or_else(unknown)
  },
  "telegram"=>{
   let Some(key)=bot_token(env)else{return unknown()};
   let body=json!({"chat_id":contact["verifiedChat"],"text":msg.text,"protect_content":true,"link_preview_options":{"is_disabled":true}});
   let Some(r)=call(&format!("https://api.telegram.org/bot{key}/sendMessage"),"",Some(body),None).await else{return unknown()};
   if (200..300).contains(&r.status)&&r.body["ok"]==true&&r.body["result"]["chat"]["id"]==contact["verifiedChat"]{
     if let Some(id)=r.body["result"]["message_id"].as_i64().filter(|x|*x>0){return outcome("accepted",id.to_string());}
   }
   if r.body["ok"]==false&&matches!(r.status,400|401|403|429){outcome("failed",String::new())}else{unknown()}
  },
  "whatsapp"=>{
   let Some(key)=secret(env,"KEPLER_CONNECT_WHATSAPP_TOKEN")else{return unknown()};
   let body=json!({"messaging_product":"whatsapp","to":t(contact,"phone").trim_start_matches('+'),"type":"template","template":{"name":cfg[wa_key(msg.topic)],"language":{"code":"ru"},"components":[{"type":"body","parameters":[{"type":"text","text":msg.text}]}]}});
   let url=format!("https://graph.facebook.com/v26.0/{}/messages",t(cfg,"whatsapp_phone_id"));
   // WhatsApp has no assumption of matching idempotent request semantics. Uncertain outcomes stay unknown.
   let Some(r)=call(&url,&key,Some(body),None).await else{return unknown();};
   if (200..300).contains(&r.status){if let Some(id)=provider_id(&r.body["messages"][0]["id"]){return outcome("accepted",id);}}
   if matches!(r.status,400|401|403|422|429){outcome("failed",String::new())}else{unknown()}
  },_=>unknown()
 }
}
pub async fn status(env:&Env,channel:&str,id:&str)->Option<&'static str>{
 let (url,key)=match channel{
 "sms" if digits(id)=>(format!("https://devsms.uz/api/v1/sms/{id}"),secret(env,"DEVSMS_API_TOKEN")?),
 "email" if mail_id(id)=>(format!("https://api.resend.com/emails/{id}"),secret(env,"RESEND_API_KEY")?),_=>return None};
 let r=call(&url,&key,None,None).await?;
 terminal(channel,id,&r)
}
