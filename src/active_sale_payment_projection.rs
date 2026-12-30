//! Pure ledger projection; compiled in host tests and WASM.
use serde_json::{json,Value};
use std::collections::{BTreeMap,BTreeSet};
pub(crate) fn t<'a>(v:&'a Value,k:&str)->&'a str{v[k].as_str().unwrap_or("")}
pub(crate) fn uuid(s:&str)->bool{s.len()==36&&s!="00000000-0000-0000-0000-000000000000"&&s.bytes().enumerate().all(|(i,b)|if [8,13,18,23].contains(&i){b==b'-'}else{b.is_ascii_digit()||(b'a'..=b'f').contains(&b)})}
pub(crate) fn minor(v:&Value)->Option<i64>{let s=v.as_str()?;if s.is_empty()||s.len()>12||!s.bytes().all(|b|b.is_ascii_digit()){return None;}s.parse::<i64>().ok()}
pub(crate) fn date(s:&str)->Option<String>{
 let raw=s.strip_suffix('Z').or_else(||s.strip_suffix("+00:00"))?;
 let (base,frac)=raw.split_once('.').unwrap_or((raw,""));
 if base.len()!=19||!base.bytes().enumerate().all(|(i,c)|match i{4|7=>c==b'-',10=>c==b'T',13|16=>c==b':',_=>c.is_ascii_digit()})||frac.len()>9||!frac.bytes().all(|c|c==b'0')||(raw.contains('.')&&frac.is_empty()){return None;}
 Some(format!("{base}Z"))
}
fn normalize(mut v:Value)->Option<Value>{
 let m=v.as_object_mut()?;for k in ["journey_id","agency_id","group_id","corporate_id","invoice_ref"]{m.entry(k).or_insert(Value::Null);}
 let cs=v["components"].as_array_mut()?;for c in cs.iter_mut(){let d=c["definition"].as_object_mut()?;for k in ["partner_id","due_at"]{d.entry(k).or_insert(Value::Null);}if !c["definition"]["due_at"].is_null(){c["definition"]["due_at"]=json!(date(t(&c["definition"],"due_at"))?);}}
 cs.sort_by_key(|c|t(&c["definition"],"id").to_owned());
 let ins=v["installments"].as_array_mut()?;for i in ins.iter_mut(){i["due_at"]=json!(date(t(i,"due_at"))?);i["shares"].as_array_mut()?.sort_by_key(|v|t(v,"component_id").to_owned());}ins.sort_by_key(|v|t(v,"id").to_owned());Some(v)
}
fn equal(a:&Value,b:&Value)->bool{match(a,b){(Value::Object(x),Value::Object(y))=>x.len()==y.len()&&x.iter().all(|(k,v)|y.get(k).is_some_and(|w|equal(v,w))),(Value::Array(x),Value::Array(y))=>x.len()==y.len()&&x.iter().zip(y).all(|(v,w)|equal(v,w)),_=>a==b}}
pub(crate) fn matches_contract(expected:&Value,actual:&Value)->bool{normalize(expected.clone()).zip(normalize(actual.clone())).is_some_and(|(e,a)|equal(&e,&a))}
pub(crate) fn projection(c:&Value,p:&Value,tenant:&str)->Option<Value>{
 let id=t(c,"booking_id");if p["source"]!="payments.travel.financial-review.v1"||p["tenant_id"]!=tenant||p["booking_id"]!=id||p["view"]["contract"]["id"]!=id||!matches_contract(c,&p["view"]["contract"]["request"]){return None;}
 let total=minor(&c["money"]["amount_minor"])?;let mut expected=BTreeMap::new();let mut sums=BTreeMap::new();
 for i in c["installments"].as_array()?{let iid=t(i,"id");sums.insert(iid,(0i64,0i64));for share in i["shares"].as_array()?{expected.insert((iid,t(share,"component_id")),minor(&share["amount_minor"])?);}}
 let mut seen=BTreeSet::new();let mut net=0i64;let mut due=0i64;let mut captured_total=0i64;let mut review=false;
 for row in p["view"]["positions"].as_array()?{let key=(t(row,"installment_id"),t(row,"component_id"));if !seen.insert(key){return None;}let original=minor(&row["original_minor"])?;if *expected.get(&key)?!=original{return None;}
 let reduced=minor(&row["reduced_minor"])?;let paid=minor(&row["captured_allocated_minor"])?;let refunded=if row.get("refunded_minor").is_none(){0}else{minor(&row["refunded_minor"])?};let d=minor(&row["due_minor"])?;let credit=minor(&row["credit_required_minor"])?;
 if reduced>original||refunded>paid||d!=(original-reduced-paid+refunded).max(0)||credit!=(paid-refunded-original+reduced).max(0){return None;}
 review|=reduced>0||refunded>0||credit>0;net=net.checked_add(paid-refunded)?;due=due.checked_add(d)?;let sum=sums.get_mut(key.0)?;sum.0=sum.0.checked_add(paid)?;sum.1=sum.1.checked_add(d)?;}
 if seen.len()!=expected.len(){return None;}
 let rows=p["view"]["installments"].as_array()?;if rows.len()!=sums.len(){return None;}let mut seen=BTreeSet::new();let mut installments=Vec::new();
 for row in rows{let iid=t(row,"installment_id");if !seen.insert(iid){return None;}let (allocated,d)=*sums.get(iid)?;let captured=minor(&row["confirmed_captured_minor"])?;let unallocated=minor(&row["unallocated_minor"])?;if allocated.checked_add(unallocated)?!=captured{return None;}captured_total=captured_total.checked_add(captured)?;review|=unallocated>0;let active=row.get("active_intent_id")?;if !active.is_null()&&!uuid(active.as_str()?){return None;}
 let amount=c["installments"].as_array()?.iter().find(|v|v["id"]==iid)?["shares"].as_array()?.iter().try_fold(0i64,|a,v|a.checked_add(minor(&v["amount_minor"])?))?;
 installments.push(json!({"id":iid,"amountMinor":amount,"dueMinor":d,"active":!active.is_null(),"overdue":row["overdue"].as_bool()?}));}
 let r=p["review"].as_object()?;for key in ["refund_open","refund_succeeded","refund_closed_other","dispute_open","dispute_closed","capture_unreviewed","capture_exception","risk_held"]{review|=r.get(key)?.as_u64()?>0;}
 let captures=r.get("capture_matched")?.as_u64()?.checked_add(r.get("capture_unreviewed")?.as_u64()?)?.checked_add(r.get("capture_exception")?.as_u64()?)?;
 if (captured_total>0)!=(captures>0)||captures>captured_total as u64{return None;}
 if !review&&net.checked_add(due)?!=total{return None;}
 Some(json!({"ok":true,"state":if review{"review"}else if net==total&&due==0{"paid"}else if net>0{"partial"}else{"unpaid"},"paidMinor":net,"dueMinor":due,"sandbox":true,"installments":installments}))
}

#[cfg(test)]
mod tests {
 use super::*;
 const SALE:&str="11111111-1111-4111-8111-111111111111";
 const TENANT:&str="22222222-2222-4222-8222-222222222222";
 const A:&str="33333333-3333-4333-8333-333333333333";
 const B:&str="44444444-4444-4444-8444-444444444444";
 const I:&str="55555555-5555-4555-8555-555555555555";
 const J:&str="66666666-6666-4666-8666-666666666666";
 fn fixture(first:bool,final_paid:bool)->(Value,Value){
  let comp=|id:&str|json!({"definition":{"id":id,"partner_id":null,"due_at":null}});
  let shares=|n:i64|json!([{"component_id":A,"amount_minor":n.to_string()},{"component_id":B,"amount_minor":n.to_string()}]);
  let c=json!({"booking_id":SALE,"money":{"currency":"USD","amount_minor":"10000"},"components":[comp(A),comp(B)],"installments":[
    {"id":I,"kind":"deposit","due_at":"2027-01-01T00:00:00Z","shares":shares(2000)},
    {"id":J,"kind":"final","due_at":"2027-02-01T00:00:00Z","shares":shares(3000)}]});
  let row=|iid:&str,cid:&str,n:i64,paid:bool|json!({"installment_id":iid,"component_id":cid,"original_minor":n.to_string(),"reduced_minor":"0","captured_allocated_minor":(if paid{n}else{0}).to_string(),"due_minor":(if paid{0}else{n}).to_string(),"credit_required_minor":"0"});
  let inst=|iid:&str,n:i64,paid:bool|json!({"installment_id":iid,"confirmed_captured_minor":(if paid{n}else{0}).to_string(),"unallocated_minor":"0","active_intent_id":null,"overdue":false});
  let p=json!({"source":"payments.travel.financial-review.v1","tenant_id":TENANT,"booking_id":SALE,
    "view":{"contract":{"id":SALE,"request":c.clone()},"positions":[row(I,A,2000,first),row(I,B,2000,first),row(J,A,3000,final_paid),row(J,B,3000,final_paid)],
      "installments":[inst(I,4000,first),inst(J,6000,final_paid)]},
    "review":{"refund_open":0,"refund_succeeded":0,"refund_closed_other":0,"dispute_open":0,"dispute_closed":0,"capture_unreviewed":0,"capture_exception":0,"risk_held":0,"capture_matched":(first as u8)+(final_paid as u8)}});
  (c,p)
 }
 #[test] fn unpaid_partial_paid_and_review(){
  for (a,b,status,amount) in [(false,false,"unpaid",0),(true,false,"partial",4000),(true,true,"paid",10000)] {
    let(c,mut p)=fixture(a,b);let v=projection(&c,&p,TENANT).unwrap();assert_eq!(v["state"],status);assert_eq!(v["paidMinor"],amount);
    p["review"]["dispute_open"]=json!(1);assert_eq!(projection(&c,&p,TENANT).unwrap()["state"],"review");
  }
 }
 #[test] fn tenant_contract_and_arithmetic_mismatch_fail_closed(){
  let(c,p)=fixture(true,false);assert!(projection(&c,&p,SALE).is_none());
  let mut changed=p.clone();changed["view"]["positions"][0]["due_minor"]=json!("1");assert!(projection(&c,&changed,TENANT).is_none());
  let mut changed=p.clone();changed["view"]["positions"][1]=changed["view"]["positions"][0].clone();assert!(projection(&c,&changed,TENANT).is_none());
  let mut changed=p;changed["view"]["contract"]["request"]["money"]["amount_minor"]=json!("9000");assert!(projection(&c,&changed,TENANT).is_none());
  assert!(date("2027-01-01T00:00:00.1Z").is_none());
 }
}
