//! Flight domain rules migrated from the unified Package Engine and FlightHub.
//! No fabricated telemetry, provider calls or destructive maintenance.
pub mod sweep;
pub mod search_cache;
pub mod airports;
pub mod aviasales;
pub mod ignav;
pub mod hub_public;
use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeDelta};
use serde_json::{json, Map, Value};

fn text(v: &Value) -> Option<String> {
    let s = v.as_str()?.trim();
    if s.is_empty() { return None; }
    let mut n = 0;
    Some(s.chars().take_while(|c| { n += c.len_utf16(); n <= 200 }).collect())
}
fn canonical(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace() && *c != '-').flat_map(char::to_uppercase).collect()
}
fn airport(s: &str) -> bool { s.len()==3 && s.bytes().all(|b| b.is_ascii_uppercase()) }
fn day(s: &str) -> Option<NaiveDate> {
    if s.len()!=10 || !s.is_ascii() { return None; }
    let d = NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?;
    (d.format("%Y-%m-%d").to_string()==s).then_some(d)
}
fn flight_number(s: &str, max: usize) -> bool {
    let b=s.as_bytes();
    if b.len()<3 || !b[..2].iter().all(|x| x.is_ascii_uppercase() || x.is_ascii_digit()) { return false; }
    let suffix = &b[2..];
    let digits = if suffix.last().is_some_and(u8::is_ascii_uppercase) { &suffix[..suffix.len()-1] } else { suffix };
    (1..=max).contains(&digits.len()) && digits.iter().all(u8::is_ascii_digit)
}
fn valid_minute(s: &str) -> bool {
    let b=s.as_bytes();
    b.len()==5 && b[2]==b':' && [b[0],b[1],b[3],b[4]].iter().all(u8::is_ascii_digit) && (b[0]-b'0')*10+b[1]-b'0'<24 && (b[3]-b'0')*10+b[4]-b'0'<60
}
fn instant(s: &str) -> Option<i64> {
    // Provider UTC timestamps may use a space, or offset +00:00. Do not infer UTC for unqualified data.
    let normalized=s.replacen(' ',"T",1);
    if let Ok(t)=DateTime::parse_from_rfc3339(&normalized){return Some(t.timestamp_millis());}
    if let Ok(t)=DateTime::parse_from_str(&normalized,"%Y-%m-%dT%H:%M:%S%.f%z"){return Some(t.timestamp_millis());}
    if normalized.is_ascii()&&normalized.len()>16&&matches!(normalized.as_bytes()[16],b'Z'|b'z'|b'+'|b'-'){
        let expanded=format!("{}:00{}",&normalized[..16],&normalized[16..]);
        return DateTime::parse_from_rfc3339(&expanded).or_else(|_|DateTime::parse_from_str(&expanded,"%Y-%m-%dT%H:%M:%S%.f%z")).ok().map(|t|t.timestamp_millis());
    }
    None
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailQuery { pub number:String, pub date:String, pub origin:String, pub destination:String, pub time:String }
impl DetailQuery {
    pub fn parse(number:&str,date:&str,origin:&str,destination:&str,time:&str) -> Option<Self> {
        let q=Self {number:canonical(number),date:date.into(),origin:canonical(origin),destination:canonical(destination),time:time.into()};
        (flight_number(&q.number,4) && day(&q.date).is_some() && airport(&q.origin) && airport(&q.destination) && q.origin!=q.destination && (q.time.is_empty() || valid_minute(&q.time))).then_some(q)
    }
    pub fn provider_url(&self) -> String {
        format!("https://aerodatabox.p.rapidapi.com/flights/number/{}/{}?dateLocalRole=Departure&withLocation=true",self.number,self.date)
    }
}
/// Select exactly one flight with the requested identity. Coordinates are optional and time-limited.
pub fn matching_detail(payload:&Value,q:&DetailQuery,now_ms:i64)->Option<Value> {
    let matches:Vec<&Value>=payload.as_array()?.iter().filter(|r| {
        text(&r["number"]).is_some_and(|s|canonical(&s)==q.number) && r["departure"]["airport"]["iata"].as_str()==Some(q.origin.as_str()) && r["arrival"]["airport"]["iata"].as_str()==Some(q.destination.as_str()) && text(&r["departure"]["scheduledTime"]["local"]).is_some_and(|s|s.get(..10)==Some(q.date.as_str()))
    }).collect();
    let exact:Vec<_>=matches.iter().copied().filter(|r|text(&r["departure"]["scheduledTime"]["local"]).is_some_and(|s|s.get(11..16)==Some(q.time.as_str()))).collect();
    let selected=if exact.len()==1 { exact[0] } else if exact.is_empty() && matches.len()==1 && q.time.is_empty() {matches[0]} else {return None};
    let d=&selected["departure"]; let a=&selected["arrival"]; let l=&selected["location"]; let ac=&selected["aircraft"];
    let mut out=Map::new();
    for (key,value) in [("status",&selected["status"]),("updatedAt",&selected["lastUpdatedUtc"]),("departureTerminal",&d["terminal"]),("departureGate",&d["gate"]),("arrivalTerminal",&a["terminal"]),("arrivalGate",&a["gate"]),("baggageBelt",&a["baggageBelt"]),("departureScheduled",&d["scheduledTime"]["local"]),("arrivalScheduled",&a["scheduledTime"]["local"]),("departureRevised",&d["revisedTime"]["local"]),("arrivalRevised",&a["revisedTime"]["local"]),("departureActual",&d["runwayTime"]["local"]),("arrivalActual",&a["runwayTime"]["local"]),("arrivalEstimatedUTC",&a["revisedTime"]["utc"]),("aircraft",&ac["model"]),("registration",&ac["reg"])] {
        if let Some(s)=text(value) {out.insert(key.into(),Value::String(s));}
    }
    if matches!(out.get("status").and_then(Value::as_str),Some("EnRoute"|"Approaching"|"Departed")) {
        if let (Some(lat),Some(lon),Some(reported))=(l["lat"].as_f64(),l["lon"].as_f64(),text(&l["reportedAtUtc"])) {
            if lat.abs()<=90.0 && lon.abs()<=180.0 && instant(&reported).is_some_and(|t|(-60_000..=900_000).contains(&now_ms.saturating_sub(t))) {
                let mut p=json!({"latitude":l["lat"].clone(),"longitude":l["lon"].clone(),"reportedAt":reported});
                for (key,value) in [("altitudeFeet",&l["altitude"]["feet"]),("speedKmh",&l["groundSpeed"]["kmPerHour"])] {if value.is_number(){p[key]=value.clone();}}
                out.insert("position".into(),p);
            }
        }
    }
    Some(Value::Object(out))
}
fn origin_offset(origin:&str)->Option<i64> {
    match origin {"JED"|"MED"|"TIF"|"RUH"|"DMM"=>Some(3),"TAS"|"FEG"|"NMA"|"AZN"|"SKD"|"BHK"|"KSQ"|"TMJ"|"UGC"|"NCU"|"NVI"=>Some(5),_=>None}
}
fn timestamp(v:&Value,origin:&str)->Option<i64> {
    let s=v.as_str()?; if !s.contains('T'){return None;}
    instant(s).or_else(|| {let offset=origin_offset(origin)?; let t=NaiveDateTime::parse_from_str(s,"%Y-%m-%dT%H:%M:%S%.f").or_else(|_|NaiveDateTime::parse_from_str(s,"%Y-%m-%dT%H:%M")).ok()?; Some(t.and_utc().timestamp_millis()-offset*3_600_000)})
}
static NULL: Value = Value::Null;
fn first<'a>(v:&'a Value,keys:&[&str])->&'a Value {keys.iter().map(|k| &v[*k]).find(|v|!v.is_null()).unwrap_or(&NULL)}
pub fn flight_expired(value:&Value,now_ms:i64)->bool {
    let parsed=value["itinerary_json"].as_str().map(|s|serde_json::from_str::<Value>(s).unwrap_or(Value::Null));
    let itinerary=parsed.as_ref().unwrap_or_else(||first(value,&["itinerary"]));
    let itinerary=if parsed.is_none() && itinerary.is_null(){value}else{itinerary};
    let legs=itinerary["legs"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let time=|leg:&Value| timestamp(first(leg,&["departure_at","departureAt"]),leg["origin"].as_str().unwrap_or(""));
    if legs.iter().any(|leg|time(leg).is_some_and(|t|t<=now_ms)){return true;}
    let dates=[first(value,&["outbound_date","date","outboundDate"]),first(value,&["inbound_date","inboundDate"])];
    let origins=[first(value,&["outbound_origin","from","origin"]),first(value,&["inbound_origin","inbound_from"])];
    dates.iter().enumerate().any(|(i,d)| {
        if legs.get(i).and_then(time).is_some(){return false;}
        let Some(d)=d.as_str().and_then(day) else{return false;};
        let offset=origin_offset(origins[i].as_str().unwrap_or("")).unwrap_or(0);
        DateTime::from_timestamp_millis(now_ms).and_then(|t|t.checked_add_signed(TimeDelta::hours(offset))).is_some_and(|t|d<t.date_naive())
    })
}
pub fn price_anomaly(current:Option<f64>,next:f64)->bool {current.is_some_and(|c|c.is_finite()&&c>0.0&&(next/c<0.5||next/c>2.0))}
pub fn public_offer_fresh(offer:&Value,now:i64)->bool {
    let Some(checked)=offer["checked_at"].as_str().and_then(instant) else{return false};
    if checked>now.saturating_add(300_000)||offer["expires_at"].as_str().and_then(instant).is_some_and(|t|t<=now)||offer["provider"]=="legacy_import"{return false;}
    let hours=if offer["provider"]=="ignav"{4}else{24};
    checked>=now.saturating_sub(hours*3_600_000)
}
/// Strict source identity, no inference or new flights from airline bots.
pub fn normalize_identity(raw:&Value,provider:&str)->Result<Value,&'static str>{
    if !matches!(provider,"ignav"|"aerodatabox"|"centrum"|"uzbekistan"|"flynas"|"legacy_import"){return Err("UNKNOWN_PROVIDER");}
    let get=|keys:&[&str]| keys.iter().filter_map(|k|raw[*k].as_str()).find(|s|!s.is_empty()).unwrap_or("").trim().to_owned();
    let airline=get(&["airline_code","airlineCode"]).to_uppercase(); let flight=canonical(&get(&["flight_number","flightNumber"]));
    let origin=get(&["origin"]).to_uppercase();let dest=get(&["destination"]).to_uppercase();let date=get(&["departure_date","departureDate"]);
    if airline.len()!=2||!airline.bytes().all(|b|b.is_ascii_alphanumeric())||!flight_number(&flight,5)||!flight.starts_with(&airline)||!airport(&origin)||!airport(&dest)||origin==dest||day(&date).is_none(){return Err("INVALID_FLIGHT_IDENTITY");}
    if matches!(provider,"centrum"|"uzbekistan"|"flynas") && !matches!((airline.as_str(),provider),("C6","centrum")|("HY","uzbekistan")|("XY","flynas")){return Err("AIRLINE_SOURCE_MISMATCH");}
    let dep=get(&["departure_at","departureAt"]);let arr=get(&["arrival_at","arrivalAt"]);
    for s in [&dep,&arr]{if !s.is_empty()&&(!s.contains('T')||instant(s).is_none()){return Err("INVALID_SCHEDULE_TIMESTAMP");}}
    let key=format!("{airline}|{flight}|{origin}|{dest}|{date}");
    Ok(json!({"airline_code":airline,"flight_number":flight,"origin":origin,"destination":dest,"departure_date":date,"departure_at":(!dep.is_empty()).then_some(dep),"arrival_at":(!arr.is_empty()).then_some(arr),"key":key}))
}

fn clipped(v:&Value,max:usize)->String{let mut n=0;v.as_str().unwrap_or("").trim().chars().take_while(|c|{n+=c.len_utf16();n<=max}).collect()}
fn fallback(s:String,f:&str)->String{if s.is_empty(){f.into()}else{s}}
fn curated_leg(v:&Value)->Option<Value>{
    let o=clipped(&v["origin"],3).to_uppercase();let d=clipped(&v["destination"],3).to_uppercase();
    let ac=clipped(&v["airline_code"],2).to_uppercase();let dep=clipped(&v["departure_at"],64);let arr=clipped(&v["arrival_at"],64);
    if !airport(&o)||!airport(&d)||o==d||instant(&dep)? >= instant(&arr)? || v["stops"].as_f64()?!=0.0{return None;}
    let duration=v["duration_minutes"].as_f64()?;if duration<=0.0||duration>5760.0{return None;}
    let mut leg=json!({"airline":fallback(clipped(&v["airline"],180),if ac.is_empty(){"Airline"}else{&ac}),"flight_number":clipped(&v["flight_number"],80),"airline_code":if ac.len()==2&&ac.bytes().all(|b|b.is_ascii_alphanumeric()){ac}else{String::new()},"origin":o,"destination":d,"departure_at":dep,"arrival_at":arr,"duration_minutes":duration.round() as u64,"stops":0,"cabin_class":fallback(clipped(&v["cabin_class"],40),"economy")});
    if let Some(segments)=v["segments"].as_array(){leg["segments"]=Value::Array(segments.iter().take(8).cloned().collect());}Some(leg)
}
/// Public recommendation never exposes row price or itinerary price. The underlying
/// SQL selects only staff-published offers; repeat the publication check here.
pub fn public_recommendation(row:&Value,now:i64)->Option<Value>{
    if row["published"].as_i64()!=Some(1)||flight_expired(row,now){return None;}
    let raw:Value=serde_json::from_str(row["itinerary_json"].as_str()?).ok()?;
    let price=&raw["price"];let amount=price["amount"].as_f64()?;let currency=clipped(&price["currency"],3).to_uppercase();let status=clipped(&price["status"],40).to_lowercase();
    if amount==0.0||!(0.0..=1_000_000.0).contains(&amount)||!airport(&currency)||!matches!(status.as_str(),""|"verified"|"unverified")||instant(&clipped(&raw["observed_at"],64)).is_none()|| (clipped(&raw["id"],180).is_empty()&&clipped(&raw["ignav_id"],180).is_empty()){return None;}
    let legs=raw["legs"].as_array()?;if !(1..=2).contains(&legs.len()){return None;}
    let normalized:Vec<Value>=legs.iter().map(curated_leg).collect::<Option<Vec<_>>>()?;
    let stored=clipped(first(row,&["offer_type"]),40).to_lowercase();let raw_type=clipped(&raw["offer_type"],40).to_lowercase();
    let typ=if legs.len()==1{"one_way"}else if matches!(stored.as_str(),"round_trip"|"paired_one_way"|"one_way"){&stored}else if row["offer_type"].is_null()&&matches!(raw_type.as_str(),"round_trip"|"paired_one_way"|"one_way"){&raw_type}else{"paired_one_way"};
    let from_sa=matches!(normalized[0]["origin"].as_str(),Some("JED"|"MED"));let to_sa=matches!(normalized[0]["destination"].as_str(),Some("JED"|"MED"));
    let raw_role=clipped(&raw["journey_role"],40).to_lowercase();let stored_role=clipped(&row["journey_role"],40).to_lowercase();
    let role=if typ!="one_way"{"complete"}else if !from_sa&&to_sa{"outbound"}else if from_sa&&!to_sa{"return"}else if matches!(raw_role.as_str(),"outbound"|"return"){&raw_role}else if matches!(stored_role.as_str(),"outbound"|"return"){&stored_role}else{"outbound"};
    let array=|key:&str|row[key].as_str().and_then(|s|serde_json::from_str::<Vec<String>>(s).ok()).unwrap_or_default();
    Some(json!({"id":row["id"],"outboundDate":row["outbound_date"],"inboundDate":row["inbound_date"],"cabinClass":row["cabin_class"],"airlineCodes":array("airline_codes_json"),"airlineNames":array("airline_names_json"),"flightNumbers":array("flight_numbers_json"),"observedAt":row["observed_at"],"outbound":normalized[0],"inbound":normalized.get(1),"nonstop":true,"recommendationLabel":"iumrah recommends","offerType":typ,"journeyRole":role}))
}
pub fn valid_airport(value:&str)->Option<String>{let s=value.trim().to_uppercase();airport(&s).then_some(s)}
pub fn valid_day(value:&str)->bool{day(value).is_some()}

/// Credential limits and cooldown policy shared by all eventual AeroDataBox callers.
pub fn daily_limit(raw:Option<&str>)->Option<u32>{let n=raw.unwrap_or("5").trim().parse::<u32>().ok()?;(1..=100_000).contains(&n).then_some(n)}
fn positive_seconds(value:Option<&str>,now_ms:i64)->u64{
    let Some(n)=value.and_then(|v|v.trim().parse::<f64>().ok()).filter(|n|n.is_finite()&&*n>0.0)else{return 0;};
    let seconds=if n>1e9{(n-now_ms as f64/1000.0).max(0.0)}else{n};seconds.ceil().min(32.0*86400.0) as u64
}
pub fn provider_cooldown(status:u16,headers:&[(String,String)],now_ms:i64)->u64{
    let get=|name:&str|headers.iter().find(|(k,_)|k.eq_ignore_ascii_case(name)).map(|(_,v)|v.as_str());
    let mut seconds=0;
    for prefix in ["x-ratelimit-requests","x-rate-limit-rapid-free-plans-hard-limit"]{
        if get(&format!("{prefix}-remaining")).is_some_and(|v|v.trim().parse::<f64>().ok()==Some(0.0)){
            let delay=positive_seconds(get(&format!("{prefix}-reset")),now_ms);
            seconds=seconds.max(if delay>0{delay}else if prefix.contains("hard-limit"){30*86400}else{86400});
        }
    }
    if status==429{
        let retry=get("retry-after");let date=retry.and_then(|s|DateTime::parse_from_rfc2822(s).ok()).map(|d|((d.timestamp_millis().saturating_sub(now_ms).max(0)+999)/1000).min(32*86400) as u64).unwrap_or(0);
        seconds=seconds.max(positive_seconds(retry,now_ms)).max(date).max(positive_seconds(get("x-ratelimit-reset"),now_ms));if seconds==0{seconds=3600;}
    }
    if matches!(status,401..=403){seconds=seconds.max(3600);}seconds
}
pub const QUOTA_RESERVE: &str = "INSERT INTO aerodatabox_daily_usage(day,requests) SELECT ?1,1 WHERE NOT EXISTS(SELECT 1 FROM aerodatabox_provider_cooldown WHERE slot=?3 AND until_ms>?4) ON CONFLICT(day) DO UPDATE SET requests=requests+1 WHERE requests<?2 RETURNING requests";
pub const QUOTA_COOLDOWN: &str = "INSERT INTO aerodatabox_provider_cooldown(slot,until_ms) VALUES(?1,?2) ON CONFLICT(slot) DO UPDATE SET until_ms=MAX(until_ms,excluded.until_ms)";

/// Fare domain normalization: retain minor units, source and original observation.
/// Accept numeric JSON values only (conservative vs JS string coercion).
pub fn normalize_offer(raw:&Value,provider:&str,now:&str)->Result<Value,&'static str>{
    let amount=raw["amount_minor"].as_i64().filter(|v|*v>0&&*v<=200_000_000_000).ok_or("INVALID_FARE")?;
    let currency=raw["currency"].as_str().unwrap_or("").trim().to_uppercase();if !airport(&currency){return Err("INVALID_FARE");}
    let pax=|key:&str,default:i64|if raw[key].is_null(){Some(default)}else{raw[key].as_i64()};
    let adults=pax("adults",1).ok_or("INVALID_PASSENGERS")?;let children=pax("children",0).ok_or("INVALID_PASSENGERS")?;let infants=pax("infants",0).ok_or("INVALID_PASSENGERS")?;
    if !(1..=9).contains(&adults)||!(0..=9).contains(&children)||!(0..=adults).contains(&infants){return Err("INVALID_PASSENGERS");}
    let checked=raw["observed_at"].as_str().filter(|s|!s.is_empty()).or_else(||raw["checked_at"].as_str().filter(|s|!s.is_empty())).unwrap_or(now);
    let drift=instant(now).ok_or("INVALID_OBSERVATION_DATE")?.saturating_sub(instant(checked).ok_or("INVALID_OBSERVATION_DATE")?);
    if !(-300_000..=172_800_000).contains(&drift){return Err("OBSERVATION_OUTSIDE_WINDOW");}
    let opt=|key:&str,max:f64|if raw[key].is_null(){Ok(Value::Null)}else if raw[key].as_f64().is_some_and(|n|n>=0.0&&n<=max){Ok(raw[key].clone())}else{Err("INVALID_OPTIONAL_VALUE")};
    let seats=opt("seats_left",600.0)?;if !seats.is_null()&&seats.as_i64().is_none(){return Err("INVALID_SEAT_COUNT");}
    let source=raw["source_url"].as_str().filter(|s|!s.is_empty());if source.is_some_and(|s|!s.to_ascii_lowercase().starts_with("https://")||s.len()>1024){return Err("INVALID_SOURCE_URL");}if !raw["source_url"].is_null()&&raw["source_url"].as_str().is_none(){return Err("INVALID_SOURCE_URL");}
    let scope=if provider=="ignav"{"api_observed_not_bookable".to_owned()}else if matches!(provider,"centrum"|"uzbekistan"|"flynas"){"site_displayed_not_checkout_verified".to_owned()}else{fallback(clipped(&raw["price_scope"],90),"unverified")};
    Ok(json!({"amount_minor":amount,"currency":currency,"fare_brand":clipped(&raw["fare_brand"],64),"adults":adults,"children":children,"infants":infants,"price_scope":scope,"checked_at":checked,"baggage_checked_kg":opt("baggage_checked_kg",100.0)?,"baggage_cabin_kg":opt("baggage_cabin_kg",50.0)?,"seats_left":seats,"source_url":source}))
}

/// A validated public calendar query, shared by the HTTP adapter and Rust tests.
#[derive(Debug,PartialEq,Eq)]
pub struct CalendarQuery {
    pub outbound_origin:String,pub outbound_destination:String,pub inbound_origin:Option<String>,pub inbound_destination:Option<String>,
    pub signature:String,pub cabin:String,pub from:String,pub to:String,pub selected:Option<String>,pub travelers:u32,
}
impl CalendarQuery {
    pub fn parse(params:&std::collections::BTreeMap<String,String>)->Option<Self>{
        let get=|k:&str|params.get(k).map(|s|s.trim());
        let o=valid_airport(get("outbound_origin")?)?;let d=valid_airport(get("outbound_destination")?)?;if o==d{return None;}
        let opt=|k:&str|match get(k){Some(v)=>valid_airport(v).map(Some),None=>Some(None)};
        let i=opt("inbound_origin")?;let j=opt("inbound_destination")?;
        let number=|k:&str,default:Option<u32>,max:u32|match get(k){Some(v)=>v.parse::<u32>().ok().filter(|n|*n<=max),None=>default};
        let a=number("adults",None,9)?;let c=number("children",Some(0),8)?;let s=number("infants_in_seat",Some(0),8)?;let l=number("infants_on_lap",Some(0),8)?;
        let travelers=a+c+s+l;if a==0||l>a||travelers>9{return None;}
        let cabin=get("cabin_class").unwrap_or("economy").to_lowercase();if !matches!(cabin.as_str(),"economy"|"premium_economy"|"business"|"first"){return None;}
        let from=get("from")?;let to=get("to")?;let days=(day(to)?-day(from)?).num_days();if !(0..=370).contains(&days){return None;}
        let selected=get("selected_outbound");if selected.is_some_and(|v|day(v).is_none()||v<from||v>to){return None;}
        Some(Self{outbound_origin:o,outbound_destination:d,inbound_origin:i,inbound_destination:j,signature:format!("a{a}-c{c}-s{s}-l{l}"),cabin,from:from.into(),to:to.into(),selected:selected.map(str::to_owned),travelers})
    }
}
pub fn calendar_response(q:&CalendarQuery,automatic:Vec<Value>,curated:Vec<Value>,now_ms:i64,generated_at:&str)->Value{
    let mut observations:Vec<Value>=automatic.into_iter().filter(valid_calendar_row).collect();
    for mut row in curated.into_iter().filter(valid_calendar_row).filter(|r|!flight_expired(r,now_ms)){
        if let Some(o)=row.as_object_mut(){for key in ["itinerary_json","outbound_origin","inbound_origin"]{o.remove(key);}}
        observations.push(row);
    }
    let fare=|r:&Value|r["min_per_traveler_fare"].as_f64().unwrap_or(f64::INFINITY);
    let mut prices: Vec<Value> = Vec::new();
    let mut indices: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for row in &observations {
        let date = row["outbound_date"].as_str().unwrap_or("");
        if let Some(&index) = indices.get(date) {
            if fare(row) < fare(&prices[index]) {
                prices[index] = row.clone();
            }
        } else {
            indices.insert(date, prices.len());
            prices.push(row.clone());
        }
    }
    let mut suggestions=observations.clone();suggestions.sort_by(|a,b|fare(a).total_cmp(&fare(b)).then_with(||a["outbound_date"].as_str().cmp(&b["outbound_date"].as_str())));suggestions.truncate(6);
    json!({"ok":true,"route":{"outbound_origin":q.outbound_origin,"outbound_destination":q.outbound_destination,"inbound_origin":q.inbound_origin,"inbound_destination":q.inbound_destination},"passenger_signature":q.signature,"cabin_class":q.cabin,"prices":prices,"observations":observations,"suggestions":suggestions,"generated_at":generated_at})
}
fn valid_calendar_row(r:&Value)->bool{
    r["outbound_date"].as_str().is_some_and(valid_day)&&r["min_per_traveler_fare"].as_f64().is_some_and(|n|n.is_finite()&&n>0.0)&&r["min_total_fare"].as_f64().is_some_and(|n|n.is_finite()&&n>0.0)&&r["currency"].as_str().is_some_and(airport)
}

/// Resolve a published itinerary only. Price is deliberately disclosed only at
/// selection, not in the recommendation carousel. Never request a provider.
pub fn resolve_selection(payload:&Value,rows:&[Value],now_ms:i64,now:&str)->Result<Value,(u16,&'static str)>{
    let count=payload["travelerCount"].as_u64().or_else(||payload["travelerCount"].as_str()?.parse().ok()).filter(|n|(1..=9).contains(n)).ok_or((400,"INVALID_TRAVELER_COUNT"))?;
    let ap=|k:&str|valid_airport(payload[k].as_str().unwrap_or("")).ok_or((400,"INVALID_CURATED_ROUTE"));
    let o=ap("origin")?;let d=ap("outboundDestination")?;let i=ap("returnOrigin")?;let j=ap("returnDestination")?;if o!=j{return Err((400,"INVALID_CURATED_ROUTE"));}
    let complete=clipped(&payload["completeID"],180);let outbound=clipped(&payload["outboundID"],180);let inbound=clipped(&payload["returnID"],180);
    if complete.is_empty()&&(outbound.is_empty()||inbound.is_empty()){return Err((400,"INCOMPLETE_CURATED_SELECTION"));}
    let fetch=|id:&str|rows.iter().find(|r|r["id"].as_str()==Some(id)&&r["published"].as_i64()==Some(1)&&!flight_expired(r,now_ms)).ok_or((404,"CURATED_FLIGHT_NOT_FOUND"));
    let rec=|row:&Value|public_recommendation(row,now_ms).ok_or((409,"INVALID_CURATED_ITINERARY"));
    let currency=|row:&Value|row["currency"].as_str().unwrap_or("").to_uppercase();let fare=|row:&Value|row["per_traveler_fare"].as_f64().unwrap_or(f64::NAN);
    let (a,b,c,total,id)=if !complete.is_empty(){let r=fetch(&complete)?;let v=rec(r)?;if v["inbound"].is_null(){return Err((409,"INVALID_CURATED_ITINERARY"));}(v["outbound"].clone(),v["inbound"].clone(),currency(r),fare(r)*count as f64,format!("curated:{complete}"))}
    else{let r=fetch(&outbound)?;let t=fetch(&inbound)?;let a=rec(r)?;let b=rec(t)?;if !a["inbound"].is_null()||!b["inbound"].is_null(){return Err((409,"INVALID_CURATED_ITINERARY"));}if a["offerType"]!="one_way"||b["offerType"]!="one_way"||a["journeyRole"]!="outbound"||b["journeyRole"]!="return"{return Err((404,"CURATED_FLIGHT_NOT_FOUND"));}if currency(r)!=currency(t){return Err((409,"CURATED_CURRENCY_MISMATCH"));}(a["outbound"].clone(),b["outbound"].clone(),currency(r),(fare(r)+fare(t))*count as f64,format!("curated:{outbound}+{inbound}"))};
    if a["origin"].as_str()!=Some(o.as_str())||a["destination"].as_str()!=Some(d.as_str())||b["origin"].as_str()!=Some(i.as_str())||b["destination"].as_str()!=Some(j.as_str())||instant(b["departure_at"].as_str().unwrap_or(""))<=instant(a["departure_at"].as_str().unwrap_or("")){return Err((409,"CURATED_ROUTE_MISMATCH"));}
    if !airport(&c)||!total.is_finite()||total<=0.0||total>9_000_000.0{return Err((409,"INVALID_CURATED_FARE"));}
    let leg=|v:&Value,suffix:&str|json!({"id":format!("{id}:{suffix}"),"airline":v["airline"],"flightNumber":v["flight_number"],"airlineCode":v["airline_code"].as_str().filter(|s|!s.is_empty()),"origin":v["origin"],"destination":v["destination"],"departureAt":v["departure_at"],"arrivalAt":v["arrival_at"],"durationMinutes":v["duration_minutes"],"cabinClass":v["cabin_class"].as_str().filter(|s|!s.is_empty())});
    Ok(json!({"ok":true,"resolvedAt":now,"currency":c,"totalFare":(total*100.0).round()/100.0,"fareScope":"totalParty","providerItineraryID":id,"sourceName":"iumrah Published","outbound":leg(&a,"outbound"),"inbound":leg(&b,"inbound")}))
}

/// Public storefront, including the date-independent two-traveler hotel-card
/// baseline. Actual dated selection remains separately verified by resolve_selection.
pub fn storefront_board(rows:&[Value],origin:&str,now_ms:i64,now:&str,all:bool)->Value{
    let options:Vec<Value>=rows.iter().filter_map(|r|{
        if r["published"].as_i64()!=Some(1)||flight_expired(r,now_ms){return None;}
        let raw:Value=serde_json::from_str(r["itinerary_json"].as_str()?).ok()?;let legs=raw["legs"].as_array()?;if !(1..=2).contains(&legs.len()){return None;}
        let mut a=curated_leg(&legs[0])?;a.as_object_mut()?.remove("segments");let mut b=if legs.len()==2{curated_leg(&legs[1])?}else{Value::Null};if let Some(o)=b.as_object_mut(){o.remove("segments");}
        let total=r["total_fare"].as_f64()?;let per=r["per_traveler_fare"].as_f64()?;let count=r["traveler_count"].as_u64()?;if total<=0.0||per<=0.0||count==0{return None;}
        let currency=r["currency"].as_str()?;if !airport(&currency.to_uppercase()){return None;}
        let priority=r["priority"].as_i64().filter(|v|*v!=0).unwrap_or(100);
        let bags=if raw["bags"].is_object(){json!({"carryOn":raw["bags"]["carry_on"],"checked":raw["bags"]["checked"]})}else{Value::Null};
        Some(json!({"id":r["id"],"kind":if b.is_null(){"one_way"}else{"open_jaw"},"priority":priority,"currency":currency,"travelerCount":count,"totalFare":total,"perTravelerFare":per,"observedAt":r["observed_at"],"outbound":a,"inbound":b,"baggage":bags}))
    }).collect();
    let sort=|a:&&Value,b:&&Value|a["priority"].as_i64().cmp(&b["priority"].as_i64()).then_with(||a["perTravelerFare"].as_f64().unwrap_or(f64::INFINITY).total_cmp(&b["perTravelerFare"].as_f64().unwrap_or(f64::INFINITY))).then_with(||a["outbound"]["departure_at"].as_str().cmp(&b["outbound"]["departure_at"].as_str()));
    let usd=|r:&Value|r["currency"].as_str().is_some_and(|v|v.eq_ignore_ascii_case("USD"));
    let pair=options.iter().filter(|r|usd(r)&&r["outbound"]["origin"].as_str()==Some(origin)&&r["outbound"]["destination"]=="MED"&&r["inbound"]["origin"]=="JED"&&r["inbound"]["destination"].as_str()==Some(origin)).min_by(sort);
    let baseline=if let Some(p)=pair{let fare=p["perTravelerFare"].as_f64().unwrap_or(0.0);json!({"mode":"published_open_jaw","travelers":2,"currency":"USD","perTravelerFareUsd":fare,"totalFareUsd":fare*2.0,"outboundOfferID":p["id"],"inboundOfferID":p["id"],"outbound":p["outbound"],"inbound":p["inbound"],"observedAt":p["observedAt"]})}
    else{let a=options.iter().filter(|r|usd(r)&&r["kind"]=="one_way"&&r["outbound"]["origin"].as_str()==Some(origin)&&r["outbound"]["destination"]=="MED").min_by(sort);let b=options.iter().filter(|r|usd(r)&&r["kind"]=="one_way"&&r["outbound"]["origin"]=="JED"&&r["outbound"]["destination"].as_str()==Some(origin)).min_by(sort);match(a,b){(Some(a),Some(b))=>{let fare=a["perTravelerFare"].as_f64().unwrap_or(0.0)+b["perTravelerFare"].as_f64().unwrap_or(0.0);let observed=a["observedAt"].as_str().max(b["observedAt"].as_str());json!({"mode":"combined_published_one_way","travelers":2,"currency":"USD","perTravelerFareUsd":fare,"totalFareUsd":fare*2.0,"outboundOfferID":a["id"],"inboundOfferID":b["id"],"outbound":a["outbound"],"inbound":b["outbound"],"observedAt":observed})},_=>Value::Null}};
    let mut result=json!({"ok":true,"origin":origin,"generatedAt":now,"baseline":baseline,"options":options});if all{result["catalogComplete"]=json!(true);}result
}
