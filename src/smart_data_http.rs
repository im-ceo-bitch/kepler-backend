use chrono::{Months,NaiveDate};
use kepler_flight::aviasales::Query;
use serde_json::Value;
use worker::Env;
async fn load_offers(env:&Env,o:&str,d:&str,month:&str,direct:bool)->Result<Vec<Value>, &'static str>{
 let mut result=vec![];
 for page in 1..=3{
  let params=[("origin",o.to_owned()),("destination",d.to_owned()),("departure",month.to_owned()),("view",if direct{"direct"}else{"offers"}.to_owned()),("direct",direct.to_string()),("currency","usd".to_owned()),("limit","100".to_owned()),("page",page.to_string())].into_iter().map(|(k,v)|(k.to_owned(),v)).collect::<Vec<_>>();
  let rows=crate::aviasales_http::smart_offers(env,&Query::parse(&params)?).await?;
  let count=rows.len();result.extend(rows);if count<100{break}
 }
 Ok(result)
}
async fn load(env:&Env,q:&Value,today:NaiveDate,direct:bool)->Result<Vec<Value>, &'static str>{
 let origin=q["origin"].as_str().ok_or("INVALID_SMART_REQUEST")?;let month=q["month"].as_str().ok_or("INVALID_SMART_REQUEST")?;
 let next=NaiveDate::parse_from_str(&format!("{month}-01"),"%Y-%m-%d").ok().and_then(|d|d.checked_add_months(Months::new(1))).ok_or("INVALID_SMART_REQUEST")?.format("%Y-%m").to_string();
 let (o,b)=kepler_package::smart_route(q);
 let (out,current,following)=futures_util::try_join!(load_offers(env,origin,o,month,direct),load_offers(env,b,origin,month,direct),load_offers(env,b,origin,&next,direct))?;
 let back=current.into_iter().chain(following).collect::<Vec<_>>();
 kepler_package::smart_data::rank(&out,&back,q,today)
}
pub async fn pairs(env:&Env,q:&Value,today:NaiveDate)->Result<Vec<Value>, &'static str>{
 let rows=load(env,q,today,true).await?;let direct:Vec<_>=rows.into_iter().filter(|v|v["stops"]==0).collect();if !direct.is_empty(){return Ok(direct)}
 load(env,q,today,false).await
}
