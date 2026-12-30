// Private Payments v1 Travel API. Sandbox only; never accept payment status or card data from clients.
use crate::{active_sale_crypto as crypto,business_http::{query,fail}};
use futures_util::{future::{select,Either},StreamExt};
use serde_json::{json,Value};
use std::{collections::BTreeSet,time::Duration};
use crate::active_sale_payment_projection::{t,uuid,minor,date,matches_contract,projection};
use worker::{AbortController,Delay,D1Database,Env,Fetch,Headers,Method,Request,RequestInit,RequestRedirect,Response,Result};
const OWN:&str="EXISTS(SELECT 1 FROM kb_native_access a WHERE a.hash=?1 AND a.device=?2 AND a.org=s.org AND a.uid=s.actor AND a.role IN ('owner','admin','operator'))";
const PIN:&str="INSERT INTO kb_active_pay(org,sale,tenant,deposit,contract) SELECT s.org,s.id,?5,CAST(?6 AS INTEGER),?7 FROM kb_active_sale s WHERE s.org=?3 AND s.id=?4 AND s.state='reserved' AND EXISTS(SELECT 1 FROM kb_native_access a WHERE a.hash=?1 AND a.device=?2 AND a.org=s.org AND a.uid=s.actor AND a.role IN ('owner','admin','operator')) ON CONFLICT(org,sale) DO NOTHING";
fn cfg(env:&Env,org:&str)->Option<Value>{
 let s=env.secret("KEPLER_ACTIVE_SALE_PAY_CONFIG").ok()?.to_string();let v:Value=serde_json::from_str(&s).ok()?;
 if v["mode"]!="sandbox-v1"||v["org"]!=org||!uuid(t(&v,"tenant"))||!matches!(t(&v,"host"),"payments-staging.iumrah.app"|"payments-sandbox.iumrah.app"|"payments-staging.iumrah.uz"|"payments-sandbox.iumrah.uz"){return None;}
 for key in ["travel_token","checkout_token","access_id","access_secret"]{let s=t(&v,key);if s.is_empty()||s.len()>512||!s.bytes().all(|b|(33..=126).contains(&b)){return None;}}
 Some(v)
}
async fn call(c:&Value,role:&str,path:&str,body:Option<&Value>,key:Option<&str>)->Option<Value>{
 let h=Headers::new();h.set("accept","application/json").ok()?;h.set("cache-control","no-store").ok()?;
 h.set("authorization",&format!("Bearer {}",t(c,role))).ok()?;h.set("CF-Access-Client-Id",t(c,"access_id")).ok()?;h.set("CF-Access-Client-Secret",t(c,"access_secret")).ok()?;
 let mut init=RequestInit::new();init.with_method(if body.is_some(){Method::Post}else{Method::Get}).with_redirect(RequestRedirect::Manual);
 if let Some(b)=body{h.set("content-type","application/json").ok()?;h.set("Idempotency-Key",key?).ok()?;init.with_body(Some(wasm_bindgen::JsValue::from_str(&b.to_string())));}
 init.with_headers(h);let req=Request::new_with_init(&format!("https://{}{path}",t(c,"host")),&init).ok()?;
 let ctrl=AbortController::default();let signal=ctrl.signal();let work=Box::pin(async move {
 let mut r=Fetch::Request(req).send_with_signal(&signal).await.ok()?;if !matches!(r.status_code(),200|201){return None;}
 if !r.headers().get("content-type").ok()??.split(';').next()?.trim().eq_ignore_ascii_case("application/json"){return None;}
 let mut stream=Box::pin(r.stream().ok()?);let mut bytes=Vec::new();while let Some(chunk)=stream.next().await{let b=chunk.ok()?;if b.len()>262144usize.saturating_sub(bytes.len()){return None;}bytes.extend_from_slice(&b);}
 serde_json::from_slice::<Value>(&bytes).ok()
 });let timer=Box::pin(Delay::from(Duration::from_secs(4)));match select(work,timer).await{Either::Left((r,_))=>r,Either::Right((_,pending))=>{ctrl.abort();drop(pending);None}}
}
async fn context(c:&Value,token:&str,role:&str)->bool{call(c,token,"/v1/context",None,None).await.is_some_and(|v|v["tenant_id"]==c["tenant"]&&v["role"]==role&&v["api_version"]=="v1"&&v["money_movement_enabled"]==false)}
// Config is an operator-approved, group-revision-specific quote; account IDs and amounts never supplied by the app.
fn contract(c:&Value,s:&Value,deposit:i64)->Option<Value>{
 let q=c["quotes"].get(t(s,"group_id"))?;if q["revision"]!=s["group_revision"]{return None;}
 let party=s["party"].as_i64()?;let total=s["unit_minor"].as_i64()?.checked_mul(party)?;
 if !(0..=total).contains(&deposit)||total>500_000_000||!uuid(t(q,"collection_account_id")){return None;}
 let lines=q["components"].as_array()?;if !(2..=32).contains(&lines.len()){return None;}
 let mut components=Vec::new();let mut amounts=Vec::new();let mut sum=0i64;let mut accounts=BTreeSet::from([t(q,"collection_account_id")]);let mut refs=BTreeSet::new();
 for line in lines{
 let service=t(line,"service_kind");let kind=match service{"flight"|"hotel"|"visa"|"transfer"|"guide"|"esim"|"insurance"|"other"=>"supplier","operator_commission"|"processor_fee"|"platform_margin"=>service,_=>return None};
 let account=t(line,"payable_account_id");let reference=t(line,"reference_id");if !uuid(account)||!accounts.insert(account)||!uuid(reference)||!refs.insert(reference){return None;}
 let amount=line["unit_minor"].as_i64()?.checked_mul(party)?;if amount<=0{return None;}sum=sum.checked_add(amount)?;
 let id=crypto::uuid()?;let payable=kind!="platform_margin";let (partner,due)=if payable{if !uuid(t(line,"partner_id")){return None;}(json!(t(line,"partner_id")),json!(date(t(line,"due_at"))?))}else{(Value::Null,Value::Null)};
 components.push(json!({"definition":{"id":id,"reference_id":reference,"kind":kind,"payable_account_id":account,"partner_id":partner,"due_at":due,"rule":{"kind":"fixed","amount_minor":amount.to_string()}},"service_kind":service,"external_ref":reference,"service_units":if kind=="supplier"{party}else{0}}));amounts.push((id,amount));
 }
 if sum!=total||!components.iter().any(|v|v["definition"]["kind"]=="supplier"){return None;}
 let due=date(t(q,"final_due_at"))?;let first=date(t(q,"deposit_due_at"))?;if first>due{return None;}
 // Split with integer arithmetic, every installment has two or more positive shares.
 let mut installments=Vec::new();let split=deposit>0&&deposit<total;
 if split{
 let mut a=Vec::new();let mut b=Vec::new();let mut remaining=deposit;let mut remaining_total=total;
 for (id,n) in &amounts{let x=if remaining_total==*n{remaining}else{remaining.checked_mul(*n)?/remaining_total};remaining-=x;remaining_total-=*n;
 if x>0{a.push(json!({"component_id":id,"amount_minor":x.to_string()}));}if *n>x{b.push(json!({"component_id":id,"amount_minor":(*n-x).to_string()}));}}
 if a.len()<2||b.len()<2{return None;}
 installments.push(json!({"id":crypto::uuid()?,"kind":"deposit","due_at":first,"shares":a}));installments.push(json!({"id":crypto::uuid()?,"kind":"final","due_at":due,"shares":b}));
 }else{installments.push(json!({"id":crypto::uuid()?,"kind":"full","due_at":if deposit==0{due}else{first},"shares":amounts.iter().map(|(id,n)|json!({"component_id":id,"amount_minor":n.to_string()})).collect::<Vec<_>>()}));}
 Some(json!({"booking_id":s["id"],"booking_ref":s["id"],"package_id":s["product_id"],"agency_id":s["org"],"group_id":s["group_id"],"price_ref":format!("{}:{}",t(s,"group_id"),s["group_revision"]),"kind":"group","traveler_count":party,"money":{"currency":"USD","amount_minor":total.to_string()},"collection_account_id":q["collection_account_id"],"components":components,"installments":installments}))
}
fn response(v:Value)->Result<Response>{let mut r=Response::from_json(&v)?;r.headers_mut().set("cache-control","private, no-store")?;Ok(r)}
async fn pinned(db:&D1Database,a:&[&str])->Result<Option<Value>>{query(db,&format!("SELECT p.* FROM kb_active_pay p JOIN kb_active_sale s ON s.org=p.org AND s.id=p.sale WHERE s.org=?3 AND s.id=?4 AND {OWN}"),a)?.first::<Value>(None).await}
pub async fn dispatch(db:&D1Database,env:&Env,a:&[&str],s:&Value,parts:&[&str],method:&str,body:&Value)->Result<Response>{
 if !((method=="GET"&&parts.is_empty()) || (method=="POST"&&matches!(parts,["prepare"]|["recover"]|["checkout"]))){return fail(404,"NOT_FOUND");}
 if s["state"]!="reserved"{return fail(409,"RESERVATION_REQUIRED");}
 let total=s["unit_minor"].as_i64().unwrap_or(0)*s["party"].as_i64().unwrap_or(0);
 let existing=pinned(db,a).await?;
 if parts.is_empty()&&method=="GET"&&existing.is_none(){return response(json!({"ok":true,"state":"not_started","paidMinor":0,"dueMinor":total,"sandbox":true,"installments":[]}));}
 let Some(c)=cfg(env,a[2])else{return fail(503,"PAYMENT_SANDBOX_NOT_CONFIGURED")};
 if !context(&c,"travel_token","travel_operator").await{return fail(503,"PAYMENT_CONTEXT_UNAVAILABLE");}
 let id=t(s,"id");
 let row=if parts==["prepare"]&&method=="POST"{
 let Some(deposit)=body["depositMinor"].as_i64().filter(|n|(0..=total).contains(n))else{return fail(422,"INVALID_DEPOSIT")};
 if existing.is_none(){let Some(contract)=contract(&c,s,deposit)else{return fail(422,"APPROVED_QUOTE_REQUIRED")};let raw=contract.to_string();query(db,PIN,&[a[0],a[1],a[2],a[3],t(&c,"tenant"),&deposit.to_string(),&raw])?.run().await?;}
 let Some(row)=pinned(db,a).await?else{return fail(403,"ACCESS_DENIED")};if row["deposit"]!=deposit{return fail(409,"PAYMENT_PLAN_LOCKED");}row
 }else{let Some(r)=existing else{return fail(409,"PAYMENT_PLAN_REQUIRED")};r};
 if row["tenant"]!=c["tenant"]{return fail(503,"PAYMENT_CONTEXT_UNAVAILABLE");}
 let Ok(contract)=serde_json::from_str::<Value>(t(&row,"contract"))else{return fail(503,"PAYMENT_PLAN_UNAVAILABLE")};
 if (parts==["prepare"]||parts==["recover"])&&method=="POST"{
 if pinned(db,a).await?.is_none(){return fail(403,"ACCESS_DENIED");}
 let Some(r)=call(&c,"travel_token","/v1/travel/contracts",Some(&contract),Some(&format!("active-sale:{id}:contract"))).await else{return fail(503,"PAYMENT_RESULT_UNKNOWN")};
 if r["id"]!=id||!matches_contract(&contract,&r["request"]){return fail(503,"PAYMENT_RESULT_UNKNOWN");}
 }
 let Some(review)=call(&c,"travel_token",&format!("/v1/travel/bookings/{id}/financial-review"),None,None).await else{return fail(503,"PAYMENT_REVIEW_UNAVAILABLE")};
 let Some(mut view)=projection(&contract,&review,t(&c,"tenant"))else{return fail(503,"PAYMENT_REVIEW_UNAVAILABLE")};
 if method=="POST"&&parts==["checkout"]{
 let iid=t(body,"installmentID");if !uuid(iid)||view["state"]=="review"{return fail(409,"PAYMENT_REVIEW_REQUIRED");}
 let Some(inst)=view["installments"].as_array().and_then(|v|v.iter().find(|v|v["id"]==iid))else{return fail(422,"INVALID_INSTALLMENT")};
 if inst["dueMinor"]!=inst["amountMinor"]{return fail(409,"PAYMENT_ATTEMPT_ACTIVE_OR_REVIEW");}
 if !context(&c,"checkout_token","checkout_operator").await||pinned(db,a).await?.is_none(){return fail(503,"PAYMENT_CONTEXT_UNAVAILABLE");}
 let Some(attempt)=call(&c,"travel_token",&format!("/v1/travel/bookings/{id}/attempts"),Some(&json!({"installment_id":iid})),Some(&format!("active-sale:{id}:{iid}:attempt"))).await else{return fail(503,"PAYMENT_RESULT_UNKNOWN")};
 let intent=t(&attempt,"intent_id");if !uuid(intent)||review["view"]["installments"].as_array().and_then(|v|v.iter().find(|v|v["installment_id"]==iid)).and_then(|v|v["active_intent_id"].as_str()).is_some_and(|v|v!=intent)||attempt["booking_id"]!=id||attempt["installment_id"]!=iid||attempt["money"]["currency"]!="USD"||minor(&attempt["money"]["amount_minor"])!=inst["amountMinor"].as_i64(){return fail(503,"PAYMENT_RESULT_UNKNOWN");}
 let country=t(&c,"country");if country.len()!=2||!country.bytes().all(|b|b.is_ascii_uppercase()){return fail(503,"PAYMENT_CONTEXT_UNAVAILABLE");}
 let Some(checkout)=call(&c,"checkout_token","/v1/checkout-sessions",Some(&json!({"intent_id":intent,"country":country,"require_partial_capture":false,"max_risk_bps":0})),Some(&format!("active-sale:{id}:{iid}:checkout"))).await else{return fail(503,"PAYMENT_RESULT_UNKNOWN")};
 if !uuid(t(&checkout,"id"))||checkout["request"]["intent_id"]!=intent||checkout["money"]["currency"]!="USD"||minor(&checkout["money"]["amount_minor"])!=inst["amountMinor"].as_i64(){return fail(503,"PAYMENT_RESULT_UNKNOWN");}
 view["sessionID"]=checkout["id"].clone();view["state"]=json!("session_created");
 }else if !(parts.is_empty()&&method=="GET"||(parts==["prepare"]||parts==["recover"])&&method=="POST"){return fail(404,"NOT_FOUND");}
 if pinned(db,a).await?.is_none(){return fail(403,"ACCESS_DENIED");}response(view)
}
