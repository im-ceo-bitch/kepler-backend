//! Server-observed fare selection; no prices accepted from client requests.
use chrono::{DateTime,Duration,FixedOffset,NaiveDate,NaiveDateTime,SecondsFormat,Utc};
use serde_json::{json,Value};
fn t<'a>(v:&'a Value,k:&str)->&'a str{v[k].as_str().unwrap_or("")}
fn ap(s:&str)->bool{s.len()==3&&s.bytes().all(|b|b.is_ascii_uppercase())}
fn valid_day(s:&str)->bool{s.len()==10&&NaiveDate::parse_from_str(s,"%Y-%m-%d").is_ok()}
fn money(v:f64)->f64{(v*100.+0.5).floor()/100.}
fn num(v:&Value)->Option<f64>{v.as_f64().or_else(||v.as_str()?.parse().ok()).filter(|n|n.is_finite())}
pub fn timestamp(s:&str)->Option<DateTime<FixedOffset>>{
 DateTime::parse_from_rfc3339(s).ok().or_else(||DateTime::parse_from_str(s,"%Y-%m-%dT%H:%M:%S%.f%z").ok()).or_else(||{
  let n=NaiveDateTime::parse_from_str(s,"%Y-%m-%dT%H:%M:%S%.f").or_else(|_|NaiveDateTime::parse_from_str(s,"%Y-%m-%dT%H:%M")).ok()?;
  Some(n.and_utc().fixed_offset())
 })
}
pub fn departure_day(s:&str,airport:&str)->Option<String>{
 let d=timestamp(s)?;if DateTime::parse_from_rfc3339(s).is_err(){return Some(d.date_naive().to_string())}
 let off=match airport{"TAS"|"FEG"|"NMA"|"AZN"|"SKD"|"BHK"|"KSQ"|"TMJ"|"UGC"|"NCU"|"NVI"=>5,"JED"|"MED"|"TIF"|"RUH"|"DMM"=>3,_=>return s.get(..10).map(str::to_owned)};
 Some(d.with_timezone(&FixedOffset::east_opt(off*3600)?).date_naive().to_string())
}
pub fn normalized_leg(v:&Value)->Option<Value>{
 let o=t(v,"origin").to_uppercase();let d=t(v,"destination").to_uppercase();let depart=t(v,"departure_at");let arrive=t(v,"arrival_at");
 if !ap(&o)||!ap(&d)||o==d||timestamp(depart)? >= timestamp(arrive)?{return None}
 Some(json!({"origin":o,"destination":d,"departureAt":depart,"arrivalAt":arrive}))
}
pub fn fare(id:&str,provider:&str,total:f64,observed:&str,day:&str)->Result<Value,&'static str>{
 if !total.is_finite()||total<=0.||!valid_day(day){return Err("INVALID_FLIGHT_FARE")}
 let total=money(total);Ok(json!({"candidateId":id,"amount":total,"currency":"USD","fareScope":"totalParty","providerId":provider,"observedAt":observed,"travelDate":day,"normalizedGroupUsd":total}))
}
pub fn curated(id:&str,rows:&[Value],pax:u64,now:&str)->Result<(Value,Value),&'static str>{
 if !(1..=2).contains(&rows.len())||rows.iter().any(|r|r["published"].as_i64()!=Some(1)){return Err("CURATED_FLIGHT_NOT_FOUND")}
 if rows.iter().any(|r|!t(r,"currency").eq_ignore_ascii_case("USD")){return Err("FLIGHT_CURRENCY_UNSUPPORTED")}
 let mut legs=vec![];let mut total=0.;let mut observed="";
 for row in rows{
  let per=num(&row["per_traveler_fare"]).filter(|n|*n>0.).ok_or("INVALID_FLIGHT_FARE")?;
  let raw:Value=serde_json::from_str(t(row,"itinerary_json")).map_err(|_|"INVALID_FLIGHT_DATE")?;
  let items=raw["legs"].as_array().filter(|v|!v.is_empty()&&v.len()<=2).ok_or("INVALID_FLIGHT_DATE")?;
  if rows.len()==2&&items.len()!=1{return Err("INVALID_CURATED_ITINERARY")}
  for item in items{legs.push(normalized_leg(item).ok_or("INVALID_FLIGHT_DATE")?);}
  total+=per*pax as f64;observed=observed.max(t(row,"observed_at"));
 }
 if legs.len()==2&&timestamp(t(&legs[1],"departureAt"))<=timestamp(t(&legs[0],"arrivalAt")){return Err("FLIGHT_QUOTE_ROUTE_MISMATCH")}
 let day=t(&legs[0],"departureAt").get(..10).ok_or("INVALID_FLIGHT_DATE")?;
 let fare=fare(id,"iumrah Published",total,if observed.is_empty(){now}else{observed},day)?;
 Ok((fare,json!({"outbound":legs[0],"inbound":legs.get(1)})))
}
pub fn ignav(id:&str,cached:&Value,pax:u64,day:&str,now:&str)->Result<(Value,Value),&'static str>{
 let item=cached["itineraries"].as_array().and_then(|items|items.iter().find(|v|v["id"]==id||v["ignav_id"]==id)).ok_or("FLIGHT_FARE_NOT_FOUND")?;
 let p=&item["price"];let price=num(&p["amount"]).filter(|n|*n>0.).ok_or("INVALID_FLIGHT_FARE")?;
 if !t(p,"currency").eq_ignore_ascii_case("USD")||!t(p,"status").eq_ignore_ascii_case("verified"){return Err("INVALID_FLIGHT_FARE")}
 let scope=if item["fare_scope"]=="perPassenger"{"perPassenger"}else{"totalParty"};
 let group=if scope=="perPassenger"{price*pax as f64}else{price};
 let mut f=fare(id,if t(item,"source_name").is_empty(){"Ignav"}else{t(item,"source_name")},group,if !t(item,"observed_at").is_empty(){t(item,"observed_at")}else if !t(cached,"observed_at").is_empty(){t(cached,"observed_at")}else{now},day)?;
 f["fareScope"]=json!(scope);f["amount"]=json!(money(price));
 let legs=item["legs"].as_array().ok_or("INVALID_FLIGHT_DATE")?;
 let outbound=legs.first().and_then(normalized_leg).ok_or("INVALID_FLIGHT_DATE")?;
 let inbound=legs.get(1).and_then(normalized_leg);
 Ok((f,json!({"outbound":outbound,"inbound":inbound})))
}
#[derive(Debug,Clone)]
pub struct Avia {pub mode:String,pub origin:String,pub destination:String,pub departure:String,pub return_day:Option<String>,pub return_origin:String,pub return_destination:String,pub airline:String,pub flight:String,pub return_airline:String,pub return_flight:String}
fn token(v:&str)->String{v.to_ascii_uppercase().chars().filter(|c|c.is_ascii_alphanumeric()).collect()}
fn token_v(v:&Value)->String{token(&v.as_str().map(str::to_owned).unwrap_or_else(||if v.is_number(){v.to_string()}else{String::new()}))}
impl Avia{
 pub fn parse(id:&str)->Result<Self,&'static str>{
  let p:Vec<_>=id.split(':').collect();if !matches!(p.len(),10|12)||p[0]!="aviasales"||!matches!(p[1],"ow"|"rt"|"pair"){return Err("AVIASALES_IDENTITY_INVALID")}
  let o=p[2].to_uppercase();let d=p[3].to_uppercase();let ro=if p.len()==12{p[10].to_uppercase()}else{d.clone()};let rd=if p.len()==12{p[11].to_uppercase()}else{o.clone()};
  let ret=(p[5]!="-").then(||p[5].to_owned());
  if !ap(&o)||!ap(&d)||o==d||!ap(&ro)||rd!=o||ro==rd||!valid_day(p[4])||ret.as_deref().is_some_and(|d|!valid_day(d))||(p.len()==12&&p[1]!="pair"){return Err("AVIASALES_IDENTITY_INVALID")}
  if p[1]!="ow"&&ret.is_none(){return Err("AVIASALES_RETURN_REQUIRED")}
  Ok(Self{mode:p[1].into(),origin:o,destination:d,departure:p[4].into(),return_day:ret,return_origin:ro,return_destination:rd,airline:token(p[6]),flight:token(p[7]),return_airline:token(p[8]),return_flight:token(p[9])})
 }
 pub fn lookup(&self,reverse:bool)->String{
  let (o,d,day,ret)=if reverse{(&self.return_origin,&self.return_destination,self.return_day.as_deref().unwrap_or(""),None)}else{(&self.origin,&self.destination,self.departure.as_str(),if self.mode=="rt"{self.return_day.as_deref()}else{None})};
  let mut url=format!("https://api.travelpayouts.com/aviasales/v3/prices_for_dates?origin={o}&destination={d}&departure_at={day}&currency=usd&sorting=price&unique=false&direct=false&one_way={}&limit=100&page=1",ret.is_none());
  if let Some(ret)=ret{url.push_str(&format!("&return_at={ret}"))}url
 }
}
fn match_carrier(v:&Value,a:&str,f:&str)->bool{
 let airline=token_v(&v["airline"]);let flight=token_v(&v["flight_number"]);
 // Preserve the legacy tolerance of absent supplier fields only when the
 // selected flight still matches by other identity fields / exact instant.
 (a.is_empty()||airline.is_empty()||airline==a)&&(f.is_empty()||flight.is_empty()||flight==f||format!("{airline}{flight}")==f)
}
fn pick<'a>(rows:&'a[Value],day:&str,a:&str,f:&str,rt:Option<&str>)->Option<&'a Value>{
 rows.iter().filter(|r|t(r,"departure_at").get(..10)==Some(day)&&num(&r["price"]).is_some_and(|p|p>0.)&&match_carrier(r,a,f)&&rt.is_none_or(|d|t(r,"return_at").get(..10)==Some(d))).min_by(|a,b|num(&a["price"]).unwrap().total_cmp(&num(&b["price"]).unwrap()))
}
fn duration(v:&Value,keys:&[&str])->i64{keys.iter().find_map(|k|num(&v[*k])).filter(|n|*n>0.&&*n<=20160.).map(|n|n as i64).unwrap_or(0)}
fn flight_leg(o:&str,d:&str,at:&str,min:i64)->Result<Value,&'static str>{
 let depart=timestamp(at).ok_or("AVIASALES_SCHEDULE_UNAVAILABLE")?;
 let arrival=depart.checked_add_signed(Duration::minutes(min)).ok_or("AVIASALES_SCHEDULE_UNAVAILABLE")?.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::Millis,true);
 // Equal departure/arrival is not verified duration; caller fails closed.
 Ok(json!({"origin":o,"destination":d,"departureAt":at,"arrivalAt":arrival}))
}
pub fn avia(id:&str,a:&Avia,rows:&[Value],back:&[Value],pax:u64,now:&str)->Result<(Value,Value),&'static str>{
 let rt=a.mode=="rt";let row=pick(rows,&a.departure,&a.airline,&a.flight,if rt{a.return_day.as_deref()}else{None}).ok_or(if rt{"AVIASALES_FARE_NOT_FOUND"}else{"AVIASALES_OUTBOUND_NOT_FOUND"})?;
 let at=t(row,"departure_at");let out=flight_leg(&a.origin,&a.destination,at,duration(row,&["duration_to","duration"]))?;
 let mut price=num(&row["price"]).ok_or("INVALID_FLIGHT_FARE")?;
 let mut inbound=Value::Null;
 if a.mode!="ow"{
  let day=a.return_day.as_deref().ok_or("AVIASALES_RETURN_REQUIRED")?;
  if rt{
   let ret=t(row,"return_at");let rt_at=timestamp(ret).ok_or("AVIASALES_SCHEDULE_UNAVAILABLE")?;
   let reverse=back.iter().find(|r|t(r,"departure_at").get(..10)==Some(day)&&num(&r["price"]).is_some_and(|p|p>0.)&&timestamp(t(r,"departure_at")).is_some_and(|d|(d-rt_at).num_milliseconds().abs()<60000)&&match_carrier(r,&a.return_airline,&a.return_flight));
   if (!a.return_airline.is_empty()||!a.return_flight.is_empty())&&reverse.is_none(){return Err("AVIASALES_RETURN_IDENTITY_UNVERIFIED")}
   let ret=reverse.map(|r|t(r,"departure_at")).unwrap_or(ret);
   let m=reverse.map(|r|duration(r,&["duration_to","duration"])).filter(|m|*m>0).unwrap_or_else(||duration(row,&["duration_back"]));
   inbound=flight_leg(&a.return_origin,&a.return_destination,ret,m)?;
  }else{
   let r=pick(back,day,&a.return_airline,&a.return_flight,None).ok_or("AVIASALES_RETURN_NOT_FOUND")?;
   price+=num(&r["price"]).ok_or("INVALID_FLIGHT_FARE")?;
   inbound=flight_leg(&a.return_origin,&a.return_destination,t(r,"departure_at"),duration(r,&["duration_to","duration"]))?;
  }
 }
 let d=departure_day(at,&a.origin).ok_or("INVALID_FLIGHT_DATE")?;
 Ok((fare(id,"Aviasales Data",price*pax as f64,now,&d)?,json!({"outbound":out,"inbound":inbound})))
}
pub fn mixed(id:&str,first:(Value,Value),second:(Value,Value),now:&str)->Result<(Value,Value),&'static str>{
 if !first.1["inbound"].is_null()||!second.1["inbound"].is_null(){return Err("MIXED_REQUIRES_ONE_WAY_FARES")}
 let a=&first.1["outbound"];let b=&second.1["outbound"];
 if a["origin"]!=b["destination"]||!matches!(t(a,"destination"),"JED"|"MED")||!matches!(t(b,"origin"),"JED"|"MED")||timestamp(t(b,"departureAt"))<=timestamp(t(a,"arrivalAt")){return Err("MIXED_ROUTE_MISMATCH")}
 let total=num(&first.0["normalizedGroupUsd"]).ok_or("INVALID_FLIGHT_FARE")?+num(&second.0["normalizedGroupUsd"]).ok_or("INVALID_FLIGHT_FARE")?;
 let day=departure_day(t(a,"departureAt"),t(a,"origin")).ok_or("INVALID_FLIGHT_DATE")?;
 Ok((fare(id,"iumrah Published + Aviasales",total,now,&day)?,json!({"outbound":a,"inbound":b})))
}
/// Verify actual itinerary route/date; reject stale or impossible duration.
pub fn check_schedule(s:&Value,legs:&[Value])->Result<(),&'static str>{
 let actual=[&s["outbound"],&s["inbound"]];
 if !(1..=2).contains(&legs.len())||actual[0].is_null()|| (legs.len()==2)!=actual[1].is_object(){return Err("FLIGHT_QUOTE_ROUTE_MISMATCH")}
 for (i,l) in legs.iter().enumerate(){let a=actual[i];let o=t(a,"origin");let depart=t(a,"departureAt");
 if a["origin"]!=l["origin"]||a["destination"]!=l["destination"]||departure_day(depart,o).as_deref()!=l["departureDate"].as_str()||timestamp(depart).zip(timestamp(t(a,"arrivalAt"))).is_none_or(|(d,a)|a<=d){return Err("FLIGHT_QUOTE_ROUTE_MISMATCH")}
 }
 if legs.len()==2&&timestamp(t(actual[1],"departureAt"))<=timestamp(t(actual[0],"arrivalAt")){return Err("FLIGHT_QUOTE_ROUTE_MISMATCH")}Ok(())
}
