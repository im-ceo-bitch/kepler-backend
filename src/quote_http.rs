//! Package-quote endpoint: all money comes from D1 or explicitly verified
//! supplier responses. No client supplier prices, no public private snapshot.
use serde_json::{json,Value};
use wasm_bindgen::JsValue;
use worker::{Env,Request,Response,Result,D1Database};
use kepler_package::quote_flights as flight;
use kepler_pricing::{booking_quote,seal};
fn s(v:&str)->JsValue{JsValue::from_str(v)}
fn t<'a>(v:&'a Value,k:&str)->&'a str{v[k].as_str().unwrap_or("")}
fn err(status:u16,e:&str)->Result<Response>{Ok(Response::from_json(&json!({"ok":false,"error":e}))?.with_status(status))}
fn failure(e:&'static str)->Result<Response>{
 let status=if matches!(e,"HOTEL_NOT_FOUND"|"CURATED_FLIGHT_NOT_FOUND"|"FLIGHT_FARE_NOT_FOUND"){404}else if matches!(e,"FLIGHT_FARE_EXPIRED"|"HOTEL_PRICE_UNAVAILABLE"|"HOTEL_ROOM_MISMATCH"){409}else if e.ends_with("_NOT_CONFIGURED")||e=="QUOTE_SEAL_NOT_CONFIGURED"{503}else{400};
 err(status,e)
}
fn int(v:&Value,min:u64,max:u64)->std::result::Result<u64,&'static str>{
 v.as_f64().or_else(||v.as_str()?.trim().parse().ok()).or_else(||if v.is_null(){Some(0.)}else{None}).filter(|n|n.is_finite()&&n.fract()==0.&&*n>=min as f64&&*n<=max as f64).map(|n|n as u64).ok_or("INVALID_NUMBER")
}
fn default_int(v:&Value,default:u64,min:u64,max:u64)->std::result::Result<u64,&'static str>{if v.is_null(){Ok(default)}else{int(v,min,max)}}
fn clip(v:&Value,n:usize)->String{v.as_str().unwrap_or("").trim().chars().take(n).collect()}
fn legs(raw:&Value,trip:&str)->std::result::Result<Vec<Value>,&'static str>{
 let items=raw["flight"]["legs"].as_array().map(Vec::as_slice).unwrap_or(&[]);
 if trip=="roundTrip"&&items.len()!=2{return Err("ROUND_TRIP_REQUIRES_TWO_LEGS")}
 if trip=="oneWay"&&items.len()!=1{return Err("ONE_WAY_REQUIRES_ONE_LEG")}
 items.iter().map(|l|{
 let o=clip(&l["origin"],3).to_uppercase();let d=clip(&l["destination"],3).to_uppercase();let day=clip(&l["departureDate"],10);
 if kepler_flight::valid_airport(&o).is_none()||kepler_flight::valid_airport(&d).is_none()||o==d||!kepler_flight::valid_day(&day){return Err("INVALID_FLIGHT_LEG")}
 Ok(json!({"origin":o,"destination":d,"departureDate":day}))
 }).collect()
}
struct Hotel {id:String,room:Option<String>,nights:u32}
fn hotel(v:&Value,label:&'static str)->std::result::Result<Hotel,&'static str>{
 if !v.is_object(){return Err(label)}
 let id=clip(&v["hotelId"],180);let room=clip(&v["roomId"],180);let nights=int(&v["nights"],1,90)? as u32;
 if id.is_empty(){return Err(label)}
 Ok(Hotel{id,room:(!room.is_empty()).then_some(room),nights})
}
async fn curated(db:&D1Database,id:&str,pax:u64,now:&str,ms:i64)->std::result::Result<(Value,Value),&'static str>{
 let ids:Vec<&str>=id.strip_prefix("curated:").ok_or("CURATED_FLIGHT_NOT_FOUND")?.split('+').map(str::trim).filter(|s|!s.is_empty()).collect();
 if !(1..=2).contains(&ids.len())||ids.len()==2&&ids[0]==ids[1]{return Err("CURATED_FLIGHT_NOT_FOUND")}
 let mut rows=vec![];for id in ids{
  let row=db.prepare(crate::flight_catalog_http::PUBLISHED).bind(&[s(id)]).map_err(|_|"PACKAGE_PREVIEW_UNAVAILABLE")?.first::<Value>(None).await.map_err(|_|"PACKAGE_PREVIEW_UNAVAILABLE")?.ok_or("CURATED_FLIGHT_NOT_FOUND")?;
  if kepler_flight::flight_expired(&row,ms){return Err("FLIGHT_FARE_EXPIRED")}rows.push(row);
 }
 flight::curated(id,&rows,pax,now)
}
async fn avia(env:&Env,id:&str,pax:u64,now:&str)->std::result::Result<(Value,Value),&'static str>{
 let a=flight::Avia::parse(id)?;let rows=crate::aviasales_http::quote_rows(env,&a.lookup(false)).await?;
 let back=if a.mode=="ow"{vec![]}else if a.mode=="rt"{crate::aviasales_http::quote_rows(env,&a.lookup(true)).await.unwrap_or_default()}else{crate::aviasales_http::quote_rows(env,&a.lookup(true)).await?};
 flight::avia(id,&a,&rows,&back,pax,now)
}
pub(crate) async fn resolve_flight(env:&Env,db:&D1Database,raw:&Value,id:&str,legs:&[Value],tr:&Value,now:&str,ms:i64)->std::result::Result<(Value,Value),&'static str>{
 let a=tr["adults"].as_u64().unwrap();let c=tr["children"].as_u64().unwrap();let i=tr["infants"].as_u64().unwrap();let pax=a+c+i;
 if id.starts_with("curated:"){return curated(db,id,pax,now,ms).await}
 if id.starts_with("aviasales:"){
  if c+i>0{return Err("AVIASALES_PARTY_FARE_UNAVAILABLE")}
  return avia(env,id,pax,now).await
 }
 if let Some(rest)=id.strip_prefix("mixed:"){
  if c+i>0{return Err("AVIASALES_PARTY_FARE_UNAVAILABLE")}
  let parts:Vec<_>=rest.split('~').collect();
  if parts.len()!=2||parts.iter().filter(|p|p.starts_with("curated:")).count()!=1||parts.iter().filter(|p|p.starts_with("aviasales:")).count()!=1{return Err("MIXED_IDENTITY_INVALID")}
  let mut list=vec![];
  for p in parts{
   if let Some(s)=p.strip_prefix("curated:"){if s.is_empty()||!s.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'_'|b'-')){return Err("MIXED_IDENTITY_INVALID")}list.push(curated(db,p,pax,now,ms).await?)}
   else{if flight::Avia::parse(p)?.mode!="ow"{return Err("MIXED_REQUIRES_ONE_WAY_FARES")}list.push(avia(env,p,pax,now).await?)}
  }
  let second=list.pop().unwrap();let first=list.pop().unwrap();return flight::mixed(id,first,second,now)
 }
 // Reuse the original broad search identity: cabin, party, legs, market.
 let f=&raw["flight"];let cabin=clip(&f["cabinClass"],30);let cabin=if cabin.is_empty(){"economy"}else{&cabin};
 if !matches!(cabin,"economy"|"premium_economy"|"business"|"first"){return Err("INVALID_CABIN")}
 let seat=default_int(&f["infantsInSeat"],0,0,8)?;let lap=default_int(&f["infantsOnLap"],0,0,8)?;
 if seat+lap!=i||lap>a{return Err("INVALID_INFANT_SPLIT")}
 let normalized:Vec<_>=legs.iter().map(|v|json!({"origin":v["origin"],"destination":v["destination"],"departure_date":v["departureDate"]})).collect();
 let b=json!({"legs":normalized,"adults":a,"children":c,"infants_in_seat":seat,"infants_on_lap":lap,"cabin_class":cabin,"allow_self_transfer":true,"market":"US"});
 let identity=kepler_flight::search_cache::search_identity(&b,ms).map_err(|_|"INVALID_FLIGHT_LEG")?;
 let key=kepler_identity::sha256_hex(&identity);
 let row=db.prepare(crate::flight_search_http::CACHE_READ).bind(&[s(&key),s(now),s(&now[..10])]).map_err(|_|"PACKAGE_PREVIEW_UNAVAILABLE")?.first::<Value>(None).await.map_err(|_|"PACKAGE_PREVIEW_UNAVAILABLE")?.ok_or("FLIGHT_FARE_EXPIRED")?;
 let cached=kepler_flight::search_cache::cached_response(&row,ms).ok_or("FLIGHT_FARE_EXPIRED")?;
 flight::ignav(id,&cached,pax,t(&legs[0],"departureDate"),now)
}
async fn hotel_cost(env:&Env,db:&D1Database,h:&Hotel,n:u32,city:&str)->std::result::Result<Value,&'static str>{
 let r=db.prepare(crate::hotel_http::COST).bind(&[s(&h.id)]).map_err(|_|"PACKAGE_PREVIEW_UNAVAILABLE")?.first::<Value>(None).await.map_err(|_|"PACKAGE_PREVIEW_UNAVAILABLE")?.ok_or("HOTEL_NOT_FOUND")?;
 if kepler_hotel::catalog_city(t(&r,"city"))!=city{return Err("HOTEL_CITY_MISMATCH")}
 crate::hotel_http::cost(env,&h.id,h.room.as_deref(),n).await.map_err(|_|"PACKAGE_PREVIEW_UNAVAILABLE")?
}
pub fn is_path(p:&str)->bool{p=="/api/package/quote"}
async fn calculate(req:&Request,env:&Env,raw:&Value)->std::result::Result<Value,&'static str>{
 let tier=clip(&raw["tier"],20);if !matches!(tier.as_str(),"economy"|"standard"|"comfort"|"luxury"){return Err("INVALID_TIER")}
 let trip=clip(&raw["tripType"],20);if !matches!(trip.as_str(),"roundTrip"|"oneWay"){return Err("INVALID_TRIP_TYPE")}
 let both=raw["includeMadinah"].as_bool().ok_or("INVALID_BOOLEAN")?;
 let t0=&raw["travelers"];let adults=int(&t0["adults"],1,9)?;let children=default_int(&t0["children"],0,0,8)?;let infants=default_int(&t0["infants"],0,0,8)?;let rooms=int(&t0["rooms"],1,9)?;
 if adults+children+infants>9{return Err("INVALID_TRAVELERS")}
 let tr=json!({"adults":adults,"children":children,"infants":infants,"rooms":rooms});
 let legs=legs(raw,&trip)?;let id=clip(&raw["flight"]["providerItineraryId"],220);if id.is_empty(){return Err("FLIGHT_REQUIRED")}
 let h=hotel(&raw["hotels"]["makkah"],"MAKKAH_HOTEL_REQUIRED")?;let m=if both{Some(hotel(&raw["hotels"]["madinah"],"MADINAH_HOTEL_REQUIRED")?)}else{None};
 let vehicle=clip(&raw["transferVehicle"],20);if !matches!(vehicle.as_str(),""|"malibu"|"carnival"|"yukon"){return Err("INVALID_TRANSFER_VEHICLE")}
 let (now,stamp)=crate::quote_gateway_http::clock().map_err(|_|"PACKAGE_PREVIEW_UNAVAILABLE")?;
 let db=env.d1("HOTELS_DB").map_err(|_|"HOTELS_DB_NOT_CONFIGURED")?;
 let (fare,schedule)=resolve_flight(env,&db,raw,&id,&legs,&tr,&stamp,now.timestamp_millis()).await?;
 flight::check_schedule(&schedule,&legs)?;
 let policy=if raw["stayPolicy"]=="hotelFirst"{"hotelFirst"}else{"balanced"};
 let today=now.with_timezone(&chrono::FixedOffset::east_opt(10800).unwrap()).date_naive();
 let mut plan=kepler_package::stay_plan(&json!({"includeMadinah":both,"requestedMakkahNights":h.nights,"requestedMadinahNights":m.as_ref().map_or(0,|m|m.nights),"stayPolicy":policy,"schedule":schedule}),today)?;
 let mut supplier=Value::Null;let mut tier=tier;
 let (mh,dh)=if !raw["nuiteeRooms"].is_null(){
   supplier=crate::nuitee_quote_http::resolve(env,&raw["nuiteeRooms"],&tr,both).await?;
   if supplier["makkah"]["hotelId"]!=h.id||supplier["madinah"]["hotelId"].as_str()!=m.as_ref().map(|v|v.id.as_str()){return Err("NUITEE_CITY_SELECTION_MISMATCH")}
   tier=t(&supplier,"tier").to_owned();
   let r=supplier["rooms"].as_array().ok_or("NUITEE_INVALID_SELECTED_RATE")?;let first=r.iter().find(|v|v["city"]=="makkah").ok_or("NUITEE_CITY_SELECTION_MISMATCH")?;let second=r.iter().find(|v|v["city"]=="madinah");
   let mut stays=vec![first];if let Some(s)=second{stays.push(s)}stays.sort_by_key(|v|t(v,"checkin"));
   if stays.len()==2&&stays[0]["checkout"]!=stays[1]["checkin"]{return Err("NUITEE_STAY_GAP_OR_OVERLAP")}
   let start=t(&legs[0],"departureDate");let end=t(legs.last().unwrap(),"departureDate");
   if trip!="roundTrip"||t(stays[0],"checkin")<start||t(stays[stays.len()-1],"checkout")!=end{return Err("NUITEE_STAY_OUTSIDE_FLIGHTS")}
   if both&&stays[0]["city"]!=if legs[0]["destination"]=="MED"{"madinah"}else{"makkah"}{return Err("NUITEE_CITY_ORDER_MISMATCH")}
   plan["source"]=json!("selectedSupplierStays");for (city,room) in [("makkah",Some(first)),("madinah",second)]{plan[format!("{city}CheckIn")]=room.map_or(Value::Null,|r|r["checkin"].clone());plan[format!("{city}CheckOut")]=room.map_or(Value::Null,|r|r["checkout"].clone());plan[format!("{city}Nights")]=supplier[city]["nights"].as_u64().map_or(json!(0),|n|json!(n));}
   let n=plan["makkahNights"].as_u64().unwrap_or(0)+plan["madinahNights"].as_u64().unwrap_or(0);plan["totalNights"]=json!(n);plan["totalDays"]=json!(n+1);let city=|r:&Value|if r["city"]=="makkah"{"Makkah"}else{"Madinah"};plan["firstCity"]=json!(city(stays[0]));plan["lastCity"]=json!(city(stays[stays.len()-1]));
   (supplier["makkah"].clone(),supplier["madinah"].clone())
 }else{
  let mh=hotel_cost(env,&db,&h,plan["makkahNights"].as_u64().unwrap_or(0) as u32,"Makkah").await?;
  let dh=if let Some(m)=m.as_ref(){hotel_cost(env,&db,m,plan["madinahNights"].as_u64().unwrap_or(0) as u32,"Madinah").await?}else{Value::Null};
  (mh,dh)
 };
 let ticket=default_int(&raw["haramain"]["ticketCount"],adults+children,0,9)?;
 let input=json!({"tier":tier,"tripType":trip,"includeMadinah":both,"travelers":tr,"meals":{"makkahLunch":raw["meals"]["makkahLunch"]==true,"makkahDinner":raw["meals"]["makkahDinner"]==true,"madinahDinner":raw["meals"]["madinahDinner"]==true},"hotelMealComponents":supplier["mealComponents"],"transferVehicle":vehicle,"includeHaramainTrain":both&&raw["haramain"]["enabled"]==true,"haramainFareClass":if raw["haramain"]["fareClass"]=="business"{"business"}else{"economy"},"haramainTicketCount":ticket,"journeyFare":fare,"makkahHotel":mh,"madinahHotel":dh});
 let random=kepler_identity::random_hex_32().ok_or("QUOTE_ENTROPY_UNAVAILABLE")?;
 let variant=b"89ab"[(random.as_bytes()[16] as usize)%4] as char;
 let quoteid=format!("server-{}-{}-4{}-{}{}-{}",&random[..8],&random[8..12],&random[13..16],variant,&random[17..20],&random[20..32]);
 let result=kepler_pricing::calculate(&input,false,&quoteid)?;let mut snapshot=result["snapshot"].clone();
 snapshot["bookingContract"]=json!({"stayPlan":plan,"stayPolicy":policy,"legs":legs,"schedule":schedule,"makkahRoomId":h.room,"madinahRoomId":m.as_ref().and_then(|v|v.room.as_deref())});
 if supplier.is_object(){
  snapshot["nuiteeRooms"]=supplier["rooms"].clone();snapshot["bookingAllowed"]=supplier["bookingAllowed"].clone();snapshot["supplierMode"]=supplier["supplierMode"].clone();snapshot["supplierReservationConfirmed"]=json!(false);
  if supplier["supplierMode"]=="sandbox"{if let Some(components)=snapshot["components"].as_array_mut(){for c in components{if matches!(t(c,"code"),"makkah_hotel"|"madinah_hotel"){c["label"]=json!(format!("{} · Sandbox",t(c,"label")));}}}}
  if snapshot["roomPolicy"]["requiresAdultException"]==true&&supplier["supplierMode"]=="production"{if let Some(a)=crate::nuitee_quote_http::approval(req,env,&tr,supplier["rooms"].as_array().unwrap()).await?{snapshot["roomApproval"]=a;snapshot["roomPolicy"]["requiresAdultException"]=json!(false)}}
 }
 let report=booking_quote::report_for_snapshot(&snapshot).ok_or("PACKAGE_PRICE_BREAKDOWN_UNAVAILABLE")?;
 snapshot["tripSummary"]=report["client"].clone();
 let proof=seal::seal(&snapshot,&crate::quote_gateway_http::key(env,false)?,now)?;
 let booking=json!({"generatorTrace":schedule,"input":{"includeMadinah":both,"flightTripType":trip},"stay":{"makkahNights":plan["makkahNights"],"madinahNights":plan["madinahNights"]},"stayPolicy":policy,"includedServices":if input["includeHaramainTrain"]==true{json!(["haramainTrain"])}else{json!([])}});
 let mut itinerary=json!([]);if let Ok(p)=kepler_package::itinerary::build("preview",&booking,"en",today){if ["makkahCheckIn","makkahCheckOut","madinahCheckIn","madinahCheckOut","firstCity","lastCity"].iter().all(|k|p["stayPlan"][*k]==plan[*k]){itinerary=p["items"].clone()}}
 Ok(json!({"totalPackagePrice":result["totalPackagePrice"],"pricePerPerson":result["pricePerPerson"],"currency":result["currency"],"isEstimated":result["isEstimated"],"quoteId":quoteid,"quoteProof":proof,"tripSummary":snapshot["tripSummary"],"roomPolicy":snapshot["roomPolicy"],"bookingAllowed":supplier["bookingAllowed"]!=false&&snapshot["roomPolicy"]["requiresAdultException"]!=true,"resolvedTier":tier,"stayPlan":plan,"itineraryPreview":itinerary}))
}
pub async fn dispatch(mut req:Request,env:&Env)->Result<Response>{
 if req.method().to_string()!="POST"{return err(405,"METHOD_NOT_ALLOWED")}
 if !crate::client_runtime::live(env) && !crate::hotel_http::fixture_enabled(env){return err(503,"PACKAGE_PREVIEW_DISABLED")}
 let bytes=req.bytes().await?;if bytes.len()>262144{return err(413,"REQUEST_TOO_LARGE")}
 let Ok(raw)=serde_json::from_slice::<Value>(&bytes)else{return err(400,"INVALID_JSON")};
 match calculate(&req,env,&raw).await{Ok(q)=>Response::from_json(&json!({"ok":true,"quote":q})),Err(e)=>failure(e)}
}
