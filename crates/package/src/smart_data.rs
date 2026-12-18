//! Deterministic ranking of recent-search cache results. No ticket availability guarantee.
use chrono::{DateTime,Duration,FixedOffset,NaiveDate};
use serde_json::{json,Value};
fn t<'a>(v:&'a Value,k:&str)->&'a str{v[k].as_str().unwrap_or("")}
fn date(v:&Value)->Option<NaiveDate>{NaiveDate::parse_from_str(t(v,"departureAt").get(..10)?,"%Y-%m-%d").ok()}
fn instant(v:&Value)->Option<DateTime<FixedOffset>>{super::quote_flights::timestamp(t(v,"departureAt"))}
fn eligible(v:&Value,o:&str,d:&str)->bool{
 t(v,"origin")==o&&t(v,"destination")==d&&t(v,"returnAt").is_empty()&&!t(v,"airlineCode").is_empty()&&!t(v,"flightNumber").is_empty()&&
 v["price"].as_f64().is_some_and(|n|n.is_finite()&&n>0.)&&v["durationMinutes"].as_f64().is_some_and(|n|n.is_finite()&&n>0.&&n<=100000.)&&v["transfers"].as_u64().is_some()&&instant(v).is_some()&&date(v).is_some()
}
pub fn rank(out:&[Value],back:&[Value],q:&Value,today:NaiveDate)->Result<Vec<Value>,&'static str>{
 if !super::smart_query(q,today){return Err("INVALID_SMART_REQUEST")}
 let (o,b)=super::smart_route(q);let origin=t(q,"origin");let duration=q["durationDays"].as_i64().unwrap();let min_nights=if q["both"]==true{2}else{1};let zone=FixedOffset::east_opt(10800).unwrap();
 let returns:Vec<_>=back.iter().filter(|v|eligible(v,b,origin)).collect();
 let mut result:Vec<Value>=vec![];
 let price=|v:&Value|v["outbound"]["price"].as_f64().unwrap()+v["inbound"]["price"].as_f64().unwrap();
 let compare=|a:&Value,b:&Value|a["stops"].as_u64().cmp(&b["stops"].as_u64()).then(a["deviation"].as_i64().cmp(&b["deviation"].as_i64())).then(price(a).total_cmp(&price(b))).then(t(a,"departureDay").cmp(t(b,"departureDay")));
 for a in out.iter().filter(|v|eligible(v,origin,o)){
  let dep=date(a).unwrap();if dep<today||!dep.to_string().starts_with(t(q,"month")){continue}
  let Some(arrival)=instant(a).unwrap().checked_add_signed(Duration::milliseconds((a["durationMinutes"].as_f64().unwrap()*60000.) as i64))else{continue};
  let arr_day=arrival.with_timezone(&zone).date_naive();
  for b in &returns{let ret=date(b).unwrap();let deviation=((ret-dep).num_days()+1-duration).abs();
   if deviation>4||(ret-arr_day).num_days()<min_nights||instant(b).unwrap()<=arrival{continue}
   let Some(stops)=a["transfers"].as_u64().unwrap().checked_add(b["transfers"].as_u64().unwrap())else{continue};
   let pair=json!({"outbound":a,"inbound":b,"departureDay":dep.to_string(),"returnDay":ret.to_string(),"deviation":deviation,"stops":stops});
   // Stable top eight, without retaining up to 180,000 candidate pairs in Worker memory.
   let index=result.partition_point(|v|!compare(v,&pair).is_gt());
   if index<8{result.insert(index,pair);result.truncate(8);}
  }
 }
 Ok(result)
}

#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn legacy_rank(){let fixture:Value=serde_json::from_str(include_str!("../../../tests/fixtures/quote-contract-parity.json")).unwrap();for f in fixture["data"].as_array().unwrap(){let date=NaiveDate::parse_from_str(f["today"].as_str().unwrap(),"%Y-%m-%d").unwrap();assert_eq!(json!(rank(f["out"].as_array().unwrap(),f["back"].as_array().unwrap(),&f["query"],date).unwrap()),f["expected"]);}}
}
