//! Organization-scoped planning persistence. Existing local Swift drafts may be
//! imported one at a time by an authenticated operator; no automatic overwrite.
use crate::business_http::{fail,query};
use serde_json::{json,Value};
use worker::{D1Database,Request,Response,Result};

pub const LOAD:&str="SELECT a.role FROM kb_access a JOIN kb_actor u ON u.hash=a.hash JOIN kb_org o ON o.id=a.org WHERE a.hash=?1 AND u.device=?2 AND a.org=?3 AND o.legal!='suspended' AND a.role IN ('owner','admin','operator')";
pub const LIST:&str="SELECT p.kind,p.id,p.revision,p.payload FROM kb_planning p WHERE p.org=?3 AND EXISTS(SELECT 1 FROM kb_access a JOIN kb_actor u ON u.hash=a.hash JOIN kb_org o ON o.id=a.org WHERE a.hash=?1 AND u.device=?2 AND a.org=p.org AND o.legal!='suspended' AND a.role IN ('owner','admin','operator')) ORDER BY p.kind,p.id LIMIT 501";
pub const CURRENT:&str="SELECT revision,payload FROM kb_planning p WHERE p.org=?3 AND p.kind=?4 AND p.id=?5 AND EXISTS(SELECT 1 FROM kb_access a JOIN kb_actor u ON u.hash=a.hash JOIN kb_org o ON o.id=a.org WHERE a.hash=?1 AND u.device=?2 AND a.org=p.org AND o.legal!='suspended' AND a.role IN ('owner','admin','operator'))";
/// The authorization predicate and expected revision are repeated at write time.
pub const UPSERT:&str="INSERT INTO kb_planning(org,kind,id,revision,payload,changed)
 SELECT a.org,?4,?5,CAST(?6 AS INTEGER)+1,?7,unixepoch() FROM kb_access a JOIN kb_actor u ON u.hash=a.hash JOIN kb_org o ON o.id=a.org
 WHERE a.hash=?1 AND u.device=?2 AND a.org=?3 AND o.legal!='suspended' AND a.role IN ('owner','admin','operator')
 AND coalesce((SELECT revision FROM kb_planning WHERE org=?3 AND kind=?4 AND id=?5),0)=CAST(?6 AS INTEGER)
 AND (CAST(?6 AS INTEGER)>0 OR (SELECT count(*) FROM kb_planning WHERE org=?3)<500)
 AND length(CAST(?7 AS BLOB)) + coalesce((SELECT sum(length(CAST(payload AS BLOB))) FROM kb_planning WHERE org=?3 AND (kind!=?4 OR id!=?5)),0)<=900000
 AND ((?4='product') OR EXISTS(SELECT 1 FROM kb_planning WHERE org=?3 AND kind='product' AND id=?8 AND payload=?9) OR (?10='1' AND CAST(?6 AS INTEGER)>0 AND EXISTS(SELECT 1 FROM kb_planning WHERE org=?3 AND kind='departure' AND id=?5 AND revision=CAST(?6 AS INTEGER))))
 ON CONFLICT(org,kind,id) DO UPDATE SET revision=excluded.revision,payload=excluded.payload,changed=excluded.changed
 WHERE kb_planning.revision=excluded.revision-1 RETURNING revision";
fn uuid(s:&str)->bool {
    s.len()==36 && s.bytes().enumerate().all(|(i,b)|if [8,13,18,23].contains(&i){b==b'-'} else {b.is_ascii_hexdigit()})
}
fn text<'a>(v:&'a Value,k:&str)->&'a str {v[k].as_str().unwrap_or("")}
fn valid_name(s:&str)->bool {!s.trim().is_empty() && s.len()<=2048 && !s.chars().any(char::is_control)}
fn swift_day(v:&Value)->Option<i64> {
    let date=v.as_f64()?;
    if !date.is_finite() || !(-978_307_200.0..=7_000_000_000.0).contains(&date){return None;}
    Some(((date+978_307_200.0+10_800.0)/86_400.0).floor() as i64)
}
fn fields(v:&Value, required:&[&str], optional:&[&str])->bool {
    v.as_object().is_some_and(|m| required.iter().all(|key|m.contains_key(*key)) &&
        m.keys().all(|key|required.contains(&key.as_str())||optional.contains(&key.as_str())))
}
fn strings(v:&Value, keys:&[&str])->bool {
    keys.iter().all(|key|v[*key].as_str().is_some_and(|s|s.len()<=4096))
}
fn integer(v:&Value,min:i64,max:i64)->bool {v.as_i64().is_some_and(|n|(min..=max).contains(&n))}
fn hotel_selection(v:&Value,city:&str)->bool {
    v.is_null() || (fields(v,&["id","name","city"],&[]) && text(v,"city")==city &&
        !text(v,"id").is_empty() && text(v,"id").len()<=512 && !text(v,"name").is_empty() && text(v,"name").len()<=2048)
}
fn wire_day(s:&str)->Option<i64> {
    let date=chrono::NaiveDate::parse_from_str(s,"%Y-%m-%d").ok()?;
    Some(date.signed_duration_since(chrono::NaiveDate::from_ymd_opt(1970,1,1)?).num_days())
}
fn flight_selection(v:&Value)->bool {
    v.is_null() || (fields(v,&["id","observedAt","outbound","inbound","outboundDay","inboundDay"],&[]) &&
        ["id","observedAt","outbound","inbound","outboundDay","inboundDay"].iter().all(|key|v[*key].as_str().is_some_and(|s|!s.is_empty())) &&
        text(v,"id").len()<=512 && text(v,"observedAt").len()<=64 &&
        text(v,"outbound").len()<=2048 && text(v,"inbound").len()<=2048 && text(v,"outbound").len()+text(v,"inbound").len()+1<=4096 &&
        ["outboundDay","inboundDay"].iter().all(|key|{let s=text(v,key);s.len()==10 && s.bytes().enumerate().all(|(i,b)|if i==4||i==7{b==b'-'}else{b.is_ascii_digit()})}))
}
fn product_shape(v:&Value)->bool{
    let keys=["id","revision","updatedAt","archived","name","source","category","origin","makkahNights","madinahNights","flightPlan","makkahHotelPlan","madinahHotelPlan","transportPlan","visaPlan","guidePlan","inclusions","conditions","currency","targetPrice"];
    fields(v,&keys,&["makkahHotel","madinahHotel","mealPlan","ziyaratPlan","additionalZiyaratPlan"]) &&
        hotel_selection(&v["makkahHotel"],"makkah") && hotel_selection(&v["madinahHotel"],"madinah") &&
        (v["makkahHotel"].is_null()||v["makkahHotel"]["name"]==v["makkahHotelPlan"]) &&
        (v["madinahHotel"].is_null()||v["madinahHotel"]["name"]==v["madinahHotelPlan"]) &&
        ["mealPlan","ziyaratPlan","additionalZiyaratPlan"].iter().all(|key|v[*key].is_null()||v[*key].as_str().is_some_and(|s|s.len()<=4096)) && uuid(text(v,"id")) && integer(&v["revision"],0,1_000_000_000) &&
        swift_day(&v["updatedAt"]).is_some() && v["archived"].is_boolean() &&
        matches!(text(v,"source"),"own"|"supplier"|"mixed") &&
        integer(&v["makkahNights"],0,90) && integer(&v["madinahNights"],0,90) &&
        strings(v,&["name","category","origin","flightPlan","makkahHotelPlan","madinahHotelPlan","transportPlan","visaPlan","guidePlan","inclusions","conditions","currency","targetPrice"])
}
fn capacity_shape(v:&Value)->bool{
    if v.is_null(){return true;}
    let room=|r:&Value|fields(r,&["single","twin","triple","quad"],&[])&&["single","twin","triple","quad"].iter().all(|k|integer(&r[*k],0,1000));
    fields(v,&["makkah","madinah","vehicles","flightSeats","returnSeats"],&[]) &&
        room(&v["makkah"]) && room(&v["madinah"]) &&
        integer(&v["flightSeats"],0,1_000_000) && integer(&v["returnSeats"],0,1_000_000) &&
        v["vehicles"].as_array().is_some_and(|a|a.len()<=1000&&a.iter().all(|row|
            fields(row,&["id","count","seats"],&[])&&uuid(text(row,"id"))&&integer(&row["count"],0,1000)&&integer(&row["seats"],1,1000)))
}
fn departure_shape(v:&Value)->bool {
    let keys=["id","revision","updatedAt","archived","product","name","startDate","endDate","salesDeadline","minimum","maximum","targetPrice","flightResource","hotelResource","transferResource","visaResource","guideResource","responsibleRole","directSales"];
    fields(v,&keys,&["capacityPlan","selectedFlight"]) && flight_selection(&v["selectedFlight"]) &&
        (v["selectedFlight"].is_null() || (wire_day(text(&v["selectedFlight"],"outboundDay"))==swift_day(&v["startDate"]) &&
            wire_day(text(&v["selectedFlight"],"inboundDay"))==swift_day(&v["endDate"]) &&
            text(v,"flightResource")==format!("{}\n{}",text(&v["selectedFlight"],"outbound"),text(&v["selectedFlight"],"inbound")))) && uuid(text(v,"id")) && integer(&v["revision"],0,1_000_000_000) &&
        v["archived"].is_boolean() && v["directSales"].is_boolean() && product_shape(&v["product"]) &&
        ["updatedAt","startDate","endDate","salesDeadline"].iter().all(|k|swift_day(&v[*k]).is_some()) &&
        integer(&v["minimum"],0,1000) && integer(&v["maximum"],0,1000) &&
        strings(v,&["name","targetPrice","flightResource","hotelResource","transferResource","visaResource","guideResource","responsibleRole"]) &&
        capacity_shape(&v["capacityPlan"])
}
fn projection(v:&Value)->Option<Value>{
    let mut v=v.clone();
    let start=swift_day(v.get("startDate")?)?;
    let end=swift_day(v.get("endDate")?)?;
    let deadline=swift_day(v.get("salesDeadline")?)?;
    v["startDay"]=json!(start);v["endDay"]=json!(end);v["deadlineDay"]=json!(deadline);Some(v)
}
pub async fn dispatch(db:&D1Database,h:&str,device:&str,org:&str,parts:&[&str],req:Request)->Result<Response>{
    dispatch_scoped(db,h,device,org,parts,req,false).await
}
pub async fn dispatch_native(db:&D1Database,h:&str,device:&str,org:&str,parts:&[&str],req:Request)->Result<Response>{
    dispatch_scoped(db,h,device,org,parts,req,true).await
}
// Same existing validated planning protocol and store. Only the fixed authority
// views differ: native sessions are device-bound but don't require step-up.
fn scoped_sql(sql:&str,native:bool)->String {
    if !native { return sql.to_owned(); }
    let scope=if sql==UPSERT || sql==CURRENT {
        "(SELECT * FROM kb_staff_planning WHERE booking=1)"
    } else { "kb_staff_planning" };
    sql.replace("kb_access",scope).replace("kb_actor","kb_native_actor")
}
fn scoped_query(db:&D1Database,sql:&str,args:&[&str],native:bool)->Result<worker::D1PreparedStatement>{
    query(db,&scoped_sql(sql,native),args)
}
async fn dispatch_scoped(db:&D1Database,h:&str,device:&str,org:&str,parts:&[&str],mut req:Request,native:bool)->Result<Response>{
    if scoped_query(db,LOAD,&[h,device,org],native)?.first::<Value>(None).await?.is_none(){return fail(403,"ACCESS_DENIED");}
    let method=req.method().to_string();
    if parts.is_empty() && method=="GET" {
        let rows=scoped_query(db,LIST,&[h,device,org],native)?.all().await?.results::<Value>()?;
        if rows.len()>500 {return fail(409,"PLANNING_PAGE_REQUIRED");}
        let mut products=Vec::new();let mut departures=Vec::new();
        for row in rows {
            let value:Value=match serde_json::from_str(text(&row,"payload")){Ok(v)=>v,Err(_)=>return fail(503,"PLANNING_CORRUPT")};
            if row["kind"]=="product"{products.push(value)}else{departures.push(value)}
        }
        return Response::from_json(&json!({"ok":true,"products":products,"departures":departures}));
    }
    let [kind,id]=parts else{return fail(404,"NOT_FOUND")};
    if method!="PUT" || !matches!(*kind,"product"|"departure") || !uuid(id){return fail(400,"INVALID_PLAN_PATH");}
    let id=id.to_ascii_uppercase();
    if req.headers().get("content-length")?.map_or(!native,|s|s.parse::<usize>().map_or(true,|n|n>65_536)){
        return fail(413,"TOO_LARGE");
    }
    let bytes=req.bytes().await?;
    if bytes.len()>65_536{return fail(413,"TOO_LARGE");}
    let body:Value=match serde_json::from_slice(&bytes){Ok(v)=>v,Err(_)=>return fail(400,"INVALID_JSON")};
    let Some(rev)=body["expectedRevision"].as_u64().filter(|n|*n<1_000_000_000) else{return fail(400,"INVALID_REVISION")};
    let mut plan=body["plan"].clone();
    if text(&plan,"id").to_ascii_uppercase()!=id || plan["revision"].as_u64()!=Some(rev) ||
        !valid_name(text(&plan,"name")) || !plan["archived"].is_boolean() {return fail(422,"INVALID_PLAN");}
    if (*kind=="product" && !product_shape(&plan)) || (*kind=="departure" && !departure_shape(&plan)) {return fail(422,"INVALID_PLAN_SCHEMA");}
    // Limit to 500 records per organization before inserting a new one.
    if rev==0 && scoped_query(db,LIST,&[h,device,org],native)?.all().await?.results::<Value>()?.len()>=500{return fail(409,"PLANNING_LIMIT");}
    let mut product_id=String::new();let mut product_json=String::new();let mut historical="0";
    let mut validation=Value::Null;
    if *kind=="departure" {
        let product=&plan["product"];
        let pid=text(product,"id");
        if !uuid(pid) || !valid_name(text(product,"name")){return fail(422,"INVALID_PRODUCT");}
        product_id=pid.to_ascii_uppercase();
        let prior=scoped_query(db,CURRENT,&[h,device,org,"departure",&id],native)?.first::<Value>(None).await?;
        let saved=scoped_query(db,CURRENT,&[h,device,org,"product",&product_id],native)?.first::<Value>(None).await?;
        let current=saved.as_ref().and_then(|v|serde_json::from_str::<Value>(text(v,"payload")).ok());
        let previous=prior.as_ref().and_then(|v|serde_json::from_str::<Value>(text(v,"payload")).ok());
        if previous.as_ref().and_then(|v|v.get("product"))==Some(product) {
            historical="1";
        } else if current.as_ref()==Some(product) {
            if !crate::operator_boundary::product_issues(product).is_empty(){return fail(422,"PRODUCT_NOT_READY");}
            let Some(row)=saved.as_ref() else{return fail(409,"PRODUCT_CHANGED")};
            product_json=text(row,"payload").to_owned();
        } else{return fail(409,"PRODUCT_CHANGED");}
        let Some(projected)=projection(&plan)else{return fail(422,"INVALID_DATES")};
        let today=((js_sys::Date::now()+10_800_000.0)/86_400_000.0).floor() as i64;
        validation=match crate::operator_boundary::departure(&projected,today){
            Ok(v)=>v,Err(code)=>json!({"readyForReview":false,"issues":[code],"bookingAllowed":false})
        };
    }
    // DRAFT only: save incomplete plans without reserving services or changing sales.
    plan["id"]=json!(id.clone());
    plan["revision"]=json!(rev+1);
    plan["updatedAt"]=json!(js_sys::Date::now()/1000.0-978_307_200.0);
    let payload=plan.to_string();
    if payload.len()>65536{return fail(413,"TOO_LARGE");}
    let Some(row)=scoped_query(db,UPSERT,&[h,device,org,kind,&id,&rev.to_string(),&payload,&product_id,&product_json,historical],native)?.first::<Value>(None).await?
    else{return fail(409,"PLAN_CHANGED")};
    if row["revision"].as_u64()!=Some(rev+1){return fail(503,"PLAN_WRITE_FAILED");}
    Response::from_json(&json!({"ok":true,"plan":plan,"validation":validation}))
}
