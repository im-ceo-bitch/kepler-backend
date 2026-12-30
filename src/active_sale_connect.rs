// Business invitation lifecycle. The recipient verifies access separately.
use crate::{active_sale_crypto as crypto,active_sale_delivery as delivery,active_sale_http::{aad,output,owned,t},business_http::{query,fail}};
use kepler_identity::{random_token,sha256_hex};
use serde_json::{json,Value};
use worker::{D1Database,Env,Response,Result};
const OWN:&str="EXISTS(SELECT 1 FROM kb_native_access a WHERE a.hash=?1 AND a.device=?2 AND a.org=s.org AND a.uid=s.actor AND a.role IN ('owner','admin','operator'))";
const ISSUE:&str="INSERT INTO kb_connect_invite(org,sale,id,actor,token_hash,token_cipher,expires)
 SELECT s.org,s.id,?5,s.actor,?6,?7,unixepoch()+172800 FROM kb_active_sale s
 WHERE s.org=?3 AND s.id=?4 AND s.state='reserved' AND s.contact IS NOT NULL
 AND NOT EXISTS(SELECT 1 FROM kb_connect_invite i WHERE i.org=s.org AND i.sale=s.id AND (i.claimed IS NOT NULL OR i.revoked IS NULL))
 AND (SELECT count(*) FROM kb_connect_invite i WHERE i.org=s.org AND i.sale=s.id AND i.created>unixepoch()-86400)<3
 AND EXISTS(SELECT 1 FROM kb_native_access a WHERE a.hash=?1 AND a.device=?2 AND a.org=s.org AND a.uid=s.actor AND a.role IN ('owner','admin','operator'))
 ON CONFLICT DO NOTHING";
const ENQUEUE:&str="INSERT INTO kb_connect_delivery(org,sale,invite,channel,attempt)
 SELECT i.org,i.sale,i.id,?6,?7 FROM kb_connect_invite i JOIN kb_active_sale s ON s.org=i.org AND s.id=i.sale
 WHERE s.org=?3 AND s.id=?4 AND i.id=?5 AND i.revoked IS NULL AND i.claimed IS NULL AND i.expires>unixepoch() AND s.state='reserved'
 AND EXISTS(SELECT 1 FROM kb_native_access a WHERE a.hash=?1 AND a.device=?2 AND a.org=s.org AND a.uid=s.actor AND a.role IN ('owner','admin','operator')) ON CONFLICT DO NOTHING";
const CLAIM:&str="UPDATE kb_connect_delivery AS x SET state='sending',changed=unixepoch()
 WHERE x.org=?3 AND x.sale=?4 AND x.invite=?5 AND x.channel=?6 AND x.state IN ('pending','blocked')
 AND EXISTS(SELECT 1 FROM kb_active_sale s JOIN kb_connect_invite i ON i.org=s.org AND i.sale=s.id WHERE s.org=x.org AND s.id=x.sale AND i.id=x.invite AND i.expires>unixepoch() AND i.revoked IS NULL AND i.claimed IS NULL AND s.state='reserved'
 AND EXISTS(SELECT 1 FROM kb_native_access a WHERE a.hash=?1 AND a.device=?2 AND a.org=s.org AND a.uid=s.actor AND a.role IN ('owner','admin','operator'))) RETURNING attempt";
pub(crate) const COMPLETE:&str="UPDATE kb_connect_delivery SET state=?5,provider_id=NULLIF(?6,''),changed=unixepoch() WHERE org=?1 AND sale=?2 AND invite=?3 AND attempt=?4 AND state='sending'";
async fn current(db:&D1Database,a:&[&str])->Result<Option<Value>>{
 query(db,&format!("SELECT i.* FROM kb_connect_invite i JOIN kb_active_sale s ON s.org=i.org AND s.id=i.sale WHERE s.org=?3 AND s.id=?4 AND {OWN} ORDER BY CASE WHEN i.claimed IS NOT NULL THEN 0 WHEN i.revoked IS NULL THEN 1 ELSE 2 END,i.created DESC,i.id DESC LIMIT 1"),a)?.first::<Value>(None).await
}
// A receipt or refund can land while the token is being opened. Check the
// invitation and the same portal gate as can_finish in one final database read.
const CHECK_SNAPSHOT:&str="SELECT b.revision,b.state,b.ready,b.reconciled,
 i.id,i.claimed,i.revoked,i.expires,unixepoch() AS now
 FROM kb_sale_portal_state b JOIN kb_native_access a ON a.org=b.org AND a.uid=b.actor
 LEFT JOIN kb_connect_invite i ON i.org=b.org AND i.sale=b.sale AND i.actor=b.actor
 WHERE a.hash=?1 AND a.device=?2 AND b.org=?3 AND b.sale=?4
 AND a.role IN ('owner','admin','operator')
 ORDER BY CASE WHEN i.claimed IS NOT NULL THEN 0 WHEN i.revoked IS NULL THEN 1 ELSE 2 END,
 i.created DESC,i.id DESC LIMIT 1";
async fn check_snapshot(db:&D1Database,a:&[&str],s:&Value,i:&Value,issued:bool)->Result<Option<Response>>{
 let Some(last)=query(db,CHECK_SNAPSHOT,a)?.first::<Value>(None).await? else{return fail(403,"ACCESS_DENIED").map(Some)};
 if last["state"]!="reserved" || last["ready"]!=1 || last["reconciled"]!=1 {
    return fail(409,"PORTAL_CHECK_REQUIRED").map(Some);
 }
 if last["revision"]!=s["revision"] || last["id"]!=i["id"] || last["revoked"]!=i["revoked"]
    || last["claimed"]!=i["claimed"] || last["expires"]!=i["expires"]
    || (issued && !last["expires"].as_i64().zip(last["now"].as_i64()).is_some_and(|(expires,now)|expires>now)) {
    return fail(409,"CONNECT_CHANGED").map(Some);
 }
 Ok(None)
}
fn active(i:&Value)->bool{i["revoked"].is_null()&&i["claimed"].is_null()&&i["expires"].as_i64().is_some_and(|e|e>(js_sys::Date::now()/1000.) as i64)}
pub(crate) fn link(token:&str)->Option<String>{
 // Fragment avoids transmitting the invitation in initial HTTP access logs.
 (token.len()==43&&token.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_'))).then(||format!("https://iumrah.app/connect#invite={token}"))
}
pub(crate) async fn contact(env:&Env,s:&Value)->Option<Value>{
 let raw=crypto::open(env,&aad(s,"contact"),s["contact"].as_str()?).await?;serde_json::from_str(&raw).ok()
}
pub(crate) fn channels(c:&Value)->Vec<&str>{
 if c["notificationConsent"]!=true{return vec![];}
 c["channels"].as_array().map(|v|v.iter().filter_map(Value::as_str).filter(|c|matches!(*c,"sms"|"email"|"whatsapp")).collect()).unwrap_or_default()
}
async fn snapshot(db:&D1Database,env:&Env,a:&[&str],s:&Value)->Result<Response>{
 let Some(i)=current(db,a).await?else{
    if let Some(error)=check_snapshot(db,a,s,&Value::Null,false).await?{return Ok(error);}
    return output(json!({"ok":true,"state":"not_created","cashPaidMinor":s["cash_paid"],"cashDueMinor":s["cash_due"],"reductionMinor":s["reductionMinor"],"cashRequestedMinor":s["cash_requested"],"ready":delivery::ready(env,a[2]),"channels":[],"documentChannels":[]}));
 };
 let ready=delivery::ready(env,a[2]);
 let state=if !i["claimed"].is_null(){"claimed"}else if !i["revoked"].is_null(){"revoked"}else if !active(&i){"expired"}else{"issued"};
 let url=if state=="issued"{
 let Some(token)=crypto::open(env,&aad(s,&format!("connect:{}",t(&i,"id"))),t(&i,"token_cipher")).await else{return fail(503,"CONNECT_VAULT_UNAVAILABLE")};
 let Some(url)=link(&token).filter(|_|sha256_hex(&token)==t(&i,"token_hash"))else{return fail(503,"CONNECT_VAULT_UNAVAILABLE")};Some(url)}else{None};
 let mut rows=Vec::new();
 let mut documents=Vec::new();
 let cfg=delivery::config(env,a[2]);
 // The ability to notify via a messenger does not imply that a guest
 // can receive a verification code. Never echo either destination to the UI.
 let mut otp_channels=Vec::new();
 if let Some(c)=cfg.as_ref().filter(|_|state=="issued"){
   // A validated primary phone is required for every reserved sale.
   if delivery::usable(env,c,"sms",delivery::Topic::Code){otp_channels.push("sms");}
   if delivery::usable(env,c,"email",delivery::Topic::Code)
      && contact(env,s).await.is_some_and(|v|!t(&v,"email").is_empty()){
     otp_channels.push("email");
   }
 }
 for mut row in query(db,include_str!("sale_delivery/summary.sql"),&[a[2],a[3],t(&i,"id")])?.all().await?.results::<Value>()?{
    let document=row["topic"]=="document";
    let topic=if document{delivery::Topic::Document}else{delivery::Topic::Invitation};
    let usable=cfg.as_ref().is_some_and(|c|delivery::usable(env,c,t(&row,"channel"),topic)
       && (!(document || row["channel"]=="telegram")||c["background"]==true));
    if row["state"]=="pending" && !usable {row["state"]=json!("blocked");}
    row["retryable"]=json!(state=="issued" && usable && row["retryable"]==1);
    if document {documents.push(row);} else {rows.push(row);}
 }
 if let Some(error)=check_snapshot(db,a,s,&i,state=="issued").await?{return Ok(error);}
 output(json!({"ok":true,"state":state,"cashPaidMinor":s["cash_paid"],"cashDueMinor":s["cash_due"],"reductionMinor":s["reductionMinor"],"cashRequestedMinor":s["cash_requested"],"ready":ready,"otpChannels":otp_channels,"inviteID":i["id"],"expires":i["expires"],"url":url,"channels":rows,"documentChannels":documents}))
}
async fn issue(db:&D1Database,env:&Env,a:&[&str],s:&Value)->Result<Response>{
 if let Some(i)=current(db,a).await?{if active(&i)||!i["claimed"].is_null(){return snapshot(db,env,a,s).await;}
 if i["revoked"].is_null(){return fail(409,"CONNECT_EXPIRED_REVOKE_FIRST");}}
 let Some(c)=contact(env,s).await else{return fail(503,"DOCUMENT_VAULT_UNAVAILABLE")};
 let Some(token)=random_token()else{return fail(503,"CONNECT_UNAVAILABLE")};let Some(id)=crypto::uuid()else{return fail(503,"CONNECT_UNAVAILABLE")};
 let Some(cipher)=crypto::seal(env,&aad(s,&format!("connect:{id}")),&token).await else{return fail(503,"CONNECT_VAULT_UNAVAILABLE")};
 let mut batch=vec![query(db,ISSUE,&[a[0],a[1],a[2],a[3],&id,&sha256_hex(&token),&cipher])?];
 for channel in channels(&c){let Some(attempt)=crypto::uuid()else{return fail(503,"CONNECT_UNAVAILABLE")};batch.push(query(db,ENQUEUE,&[a[0],a[1],a[2],a[3],&id,channel,&attempt])?);}
 db.batch(batch).await?;
 let Some(i)=current(db,a).await?else{return fail(409,"CONNECT_RATE_LIMIT_OR_DENIED")};if !active(&i)&&i["claimed"].is_null(){return fail(409,"CONNECT_RATE_LIMIT_OR_DENIED");}
 snapshot(db,env,a,s).await
}
pub async fn dispatch(db:&D1Database,env:&Env,a:&[&str],s:&Value,parts:&[&str],method:&str,body:&Value)->Result<Response>{
 if s["state"]!="reserved"{return fail(409,"RESERVATION_REQUIRED");}
 if parts.is_empty()&&method=="GET"{return snapshot(db,env,a,s).await;}
 if parts==["finish"]&&method=="POST"{return issue(db,env,a,s).await;}
 let Some(i)=current(db,a).await?else{return fail(409,"CONNECT_REQUIRED");};
 let id=t(&i,"id");if t(body,"inviteID")!=id{return fail(409,"CONNECT_CHANGED");}
 if parts==["revoke"]&&method=="POST"{
 if !i["claimed"].is_null(){return fail(409,"CONNECT_ALREADY_CLAIMED");}
 // Withdrawal does not require reconciled payments. Return only its own receipt,
 // never a concurrently reissued token through this exception to the portal gate.
 let sql=format!("UPDATE kb_connect_invite AS i SET revoked=coalesce(revoked,unixepoch()) WHERE i.org=?3 AND i.sale=?4 AND i.id=?5 AND i.claimed IS NULL AND EXISTS(SELECT 1 FROM kb_active_sale s WHERE s.org=i.org AND s.id=i.sale AND s.actor=i.actor AND s.state='reserved' AND {OWN}) RETURNING id,expires");
 let Some(receipt)=query(db,&sql,&[a[0],a[1],a[2],a[3],id])?.first::<Value>(None).await?else{return fail(409,"CONNECT_CHANGED")};
 return output(json!({"ok":true,"state":"revoked","inviteID":receipt["id"],"expires":receipt["expires"],"ready":delivery::ready(env,a[2]),"channels":[],"documentChannels":[]}));
 }
 if let ["retry",channel]=parts{
   if method!="POST"||!active(&i){return fail(409,"CONNECT_INACTIVE");}
   let topic=match t(body,"topic"){"invite"=>delivery::Topic::Invitation,"document"=>delivery::Topic::Document,_=>return fail(422,"INVALID_TOPIC")};
   let Some(cfg)=delivery::config(env,a[2]).filter(|cfg|delivery::usable(env,cfg,channel,topic))else{return fail(503,"CONNECT_UNAVAILABLE")};
   if (*channel=="telegram"||matches!(topic,delivery::Topic::Document)) && cfg["background"]!=true{return fail(503,"CONNECT_UNAVAILABLE");}
   let Some(request)=crypto::uuid()else{return fail(503,"CONNECT_UNAVAILABLE")};
   let guard=[a[0],a[1],a[2],a[3],id,*channel,t(body,"topic"),t(body,"attempt"),&request];
   if query(db,include_str!("sale_delivery/retry.sql"),&guard)?.first::<Value>(None).await?.is_none(){return fail(409,"DELIVERY_CHANGED");}
   if cfg["background"]==true{return snapshot(db,env,a,s).await;}
 }
 if let ["check",channel]=parts{
 if !active(&i)||delivery::config(env,a[2]).is_none(){return snapshot(db,env,a,s).await;}
 if method!="POST"||!matches!(*channel,"sms"|"email"|"whatsapp"){return fail(404,"NOT_FOUND");}
 let row=query(db,&format!("SELECT x.provider_id,x.state FROM kb_connect_delivery x JOIN kb_active_sale s ON s.org=x.org AND s.id=x.sale WHERE s.org=?3 AND s.id=?4 AND x.invite=?5 AND x.channel=?6 AND {OWN}"),&[a[0],a[1],a[2],a[3],id,channel])?.first::<Value>(None).await?;
 if let Some(row)=row{if matches!(t(&row,"state"),"accepted"|"unknown") {if let Some(state)=delivery::status(env,channel,t(&row,"provider_id")).await{
 query(db,"UPDATE kb_connect_delivery SET state=?5,changed=unixepoch() WHERE org=?1 AND sale=?2 AND invite=?3 AND channel=?4 AND provider_id=?6 AND state IN ('accepted','unknown')",&[a[2],a[3],id,channel,state,t(&row,"provider_id")])?.run().await?;}}}
 return snapshot(db,env,a,s).await;
 }
 let (["send",channel]|["retry",channel])=parts else{return fail(404,"NOT_FOUND")};
 if method!="POST"||!matches!(*channel,"sms"|"email"|"whatsapp")||!active(&i){return fail(409,"CONNECT_INACTIVE");}
 let Some(c)=contact(env,s).await else{return fail(503,"DOCUMENT_VAULT_UNAVAILABLE")};if !channels(&c).contains(channel){return fail(403,"CONNECT_CHANNEL_DENIED");}
 let cfg=delivery::config(env,a[2]);
 if cfg.as_ref().map_or(true,|cfg|!delivery::available(env,cfg,channel)){
 query(db,&format!("UPDATE kb_connect_delivery AS x SET state='blocked',changed=unixepoch() WHERE x.org=?3 AND x.sale=?4 AND x.invite=?5 AND x.channel=?6 AND x.state='pending' AND EXISTS(SELECT 1 FROM kb_active_sale s WHERE s.org=x.org AND s.id=x.sale AND {OWN})"),&[a[0],a[1],a[2],a[3],id,channel])?.run().await?;
 return snapshot(db,env,a,s).await;
 }
 let Some(cfg)=cfg else{return fail(503,"CONNECT_UNAVAILABLE")};
 let Some(token)=crypto::open(env,&aad(s,&format!("connect:{id}")),t(&i,"token_cipher")).await else{return fail(503,"CONNECT_VAULT_UNAVAILABLE")};
 let Some(url)=link(&token).filter(|_|sha256_hex(&token)==t(&i,"token_hash"))else{return fail(503,"CONNECT_VAULT_UNAVAILABLE")};
 let Some(claim)=query(db,CLAIM,&[a[0],a[1],a[2],a[3],id,channel])?.first::<Value>(None).await?else{return snapshot(db,env,a,s).await;};
 let attempt=t(&claim,"attempt");
 // A receipt may have changed while opening the invite. Block before any
 // provider call so a later worker can prepare the current balance.
 let key=crate::sale_delivery::request_key(db,attempt).await?;
 let proof=[attempt,&s["revision"].to_string(),&s["cash_paid"].to_string(),t(s,"contact"),t(&i,"token_hash"),a[0],a[1]];
 let manual=concat!(include_str!("sale_delivery/check_manual.sql"),"\n",include_str!("sale_delivery/manual_witness.sql"));
 if query(db,manual,&proof)?.first::<Value>(None).await?.is_none(){
 query(db,COMPLETE,&[a[2],a[3],id,attempt,"blocked",""])?.run().await?;
 return fail(409,"CONNECT_CHANGED");
 }
 let outcome=crate::sale_delivery::invitation(env,&cfg,channel,&c,&url,&key,s).await;
 // Record provider outcome even if employee session was revoked while sending; do not expose after revocation.
 query(db,COMPLETE,&[a[2],a[3],id,attempt,outcome.state,&outcome.id])?.run().await?;
 if owned(db,a).await?.is_none(){return fail(403,"ACCESS_DENIED");}snapshot(db,env,a,s).await
}
