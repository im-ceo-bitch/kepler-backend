// Auth uses existing native personal sessions, not fixture/operator credentials.
use crate::{active_sandbox as sandbox,active_sale_crypto as crypto,business_http::{query,fail}};
use serde_json::{json,Value};
use worker::{D1Database,Env,Request,Response,Result};
const ACCESS:&str="SELECT uid FROM kb_native_access WHERE hash=?1 AND device=?2 AND org=?3 AND role IN ('owner','admin','operator')";
// Status polling must not fetch encrypted contacts or traveler data. An
// authorized actor with no matching personal sale gets one row with a null id,
// while a missing membership/role gets no row at all.
const STATUS:&str="SELECT s.id,s.group_id,s.title,s.category,s.party,s.unit_minor,s.revision,s.state,s.start_day,s.changed,s.contact IS NOT NULL AS has_contact,f.paid AS cash_paid,f.total-f.paid AS cash_due,coalesce(f.reductionMinor,0) AS reductionMinor,(SELECT e.amount FROM kb_fin_event e WHERE e.org=s.org AND e.id=f.request_id) AS cash_requested
 FROM kb_native_access a
 LEFT JOIN kb_active_sale s ON s.org=a.org AND s.actor=a.uid AND s.id=?4
 LEFT JOIN kb_collection_balance f ON f.org=s.org AND f.id=s.id
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role IN ('owner','admin','operator')";
const OWN:&str="EXISTS(SELECT 1 FROM kb_native_access a WHERE a.hash=?1 AND a.device=?2 AND a.org=s.org AND a.uid=s.actor AND a.role IN ('owner','admin','operator'))";
const CREATE:&str="INSERT INTO kb_active_sale(org,id,actor,group_id,group_revision,product_id,title,category,start_day,deadline_day,party,unit_minor,capacity)
 SELECT a.org,?4,a.uid,p.id,p.revision,?7,?8,?9,CAST(?10 AS INTEGER),CAST(?11 AS INTEGER),CAST(?12 AS INTEGER),CAST(?13 AS INTEGER),CAST(?14 AS INTEGER)
 FROM kb_native_access a JOIN kb_planning p ON p.org=a.org AND p.kind='departure' AND p.id=?5 AND p.revision=CAST(?6 AS INTEGER)
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role IN ('owner','admin','operator') AND (SELECT count(*) FROM kb_active_sale WHERE org=a.org AND actor=a.uid AND state='draft')<100
 ON CONFLICT(org,id) DO NOTHING";
const RESERVE:&str="UPDATE kb_active_sale AS s SET state='reserved',revision=revision+1,changed=unixepoch()
 WHERE s.org=?3 AND s.id=?4 AND s.revision=CAST(?5 AS INTEGER) AND s.state='draft' AND s.contact IS NOT NULL
 AND s.deadline_day>=CAST((unixepoch()+10800)/86400 AS INTEGER)
 AND EXISTS(SELECT 1 FROM kb_planning p WHERE p.org=s.org AND p.kind='departure' AND p.id=s.group_id AND p.revision=s.group_revision)
 AND (SELECT count(*) FROM kb_active_traveler t WHERE t.org=s.org AND t.sale=s.id)=s.party
 AND s.party+coalesce((SELECT sum(x.party) FROM kb_active_sale x WHERE x.org=s.org AND x.group_id=s.group_id AND x.state='reserved'),0)<=s.capacity
 AND EXISTS(SELECT 1 FROM kb_native_access a WHERE a.hash=?1 AND a.device=?2 AND a.org=s.org AND a.uid=s.actor AND a.role IN ('owner','admin','operator')) RETURNING id";
const TRAVELER:&str="INSERT INTO kb_active_traveler(org,sale,slot,data,document,revision)
 SELECT s.org,s.id,CAST(?6 AS INTEGER),?7,NULLIF(?8,''),s.revision+1 FROM kb_active_sale s
 WHERE s.org=?3 AND s.id=?4 AND s.revision=CAST(?5 AS INTEGER) AND s.state='draft' AND CAST(?6 AS INTEGER) BETWEEN 1 AND s.party
 AND EXISTS(SELECT 1 FROM kb_native_access a WHERE a.hash=?1 AND a.device=?2 AND a.org=s.org AND a.uid=s.actor AND a.role IN ('owner','admin','operator'))
 ON CONFLICT(org,sale,slot) DO UPDATE SET data=excluded.data,document=coalesce(excluded.document,kb_active_traveler.document),revision=excluded.revision RETURNING slot";
pub(crate) fn t<'a>(v:&'a Value,k:&str)->&'a str{v[k].as_str().unwrap_or("")}
fn uuid(s:&str)->bool{s.len()==36&&s!="00000000-0000-0000-0000-000000000000"&&s.bytes().enumerate().all(|(i,b)|if [8,13,18,23].contains(&i){b==b'-'}else{b.is_ascii_hexdigit()})}
fn day(v:&Value)->Option<i64>{Some(((v.as_f64()?+978307200.+10800.)/86400.).floor() as i64)}
fn valid(s:&str,min:usize,max:usize)->bool{(min..=max).contains(&s.trim().chars().count())&&!s.chars().any(char::is_control)}
fn price(v:&str)->Option<i64>{
 let normalized=v.trim().replace(',',".");let (a,b)=normalized.split_once('.').unwrap_or((&normalized,""));
 if a.is_empty()||a.len()>7||b.len()>2||!a.bytes().chain(b.bytes()).all(|c|c.is_ascii_digit()){return None;}
 let n=a.parse::<i64>().ok()?.checked_mul(100)?+match b.len(){0=>0,1=>b.parse::<i64>().ok()?*10,_=>b.parse::<i64>().ok()?};
 (1..=25_000_000).contains(&n).then_some(n)
}
pub(crate) fn output(v:Value)->Result<Response>{let mut r=Response::from_json(&v)?;r.headers_mut().set("cache-control","private, no-store")?;r.headers_mut().set("x-content-type-options","nosniff")?;Ok(r)}
pub(crate) fn summary(v:&Value)->Value{let mut sale=json!({"deliveryAttention":v.get("delivery_attention").map(|x|x==1),"cashPaidMinor":v["cash_paid"],"cashDueMinor":v["cash_due"],"reductionMinor":v["reductionMinor"],"cashRequestedMinor":v["cash_requested"],"id":v["id"],"groupID":v["group_id"],"title":v["title"],"category":v["category"],"party":v["party"],"unitMinor":v["unit_minor"],"totalMinor":v["unit_minor"].as_i64().unwrap_or(0)*v["party"].as_i64().unwrap_or(0),"revision":v["revision"],"state":v["state"],"startDay":v["start_day"],"changed":v["changed"],"hasContact":!v["contact"].is_null() || v["has_contact"]==1});
 if v["mode"].is_string() && v["phase"].is_string() {
    sale["sandboxMode"]=v["mode"].clone();
    sale["sandboxPhase"]=v["phase"].clone();
 }
 sale
}
pub(crate) async fn owned(db:&D1Database,a:&[&str])->Result<Option<Value>>{query(db,&format!("SELECT s.*,f.paid AS cash_paid,f.total-f.paid AS cash_due,coalesce(f.reductionMinor,0) AS reductionMinor,(SELECT e.amount FROM kb_fin_event e WHERE e.org=s.org AND e.id=f.request_id) AS cash_requested FROM kb_active_sale s LEFT JOIN kb_collection_balance f ON f.org=s.org AND f.id=s.id WHERE s.org=?3 AND s.id=?4 AND {OWN}"),a)?.first::<Value>(None).await}
pub(crate) fn aad(s:&Value,field:&str)->String{format!("active-sale:v1:{}:{}:{}:{field}",t(s,"org"),t(s,"actor"),t(s,"id"))}
pub(crate) fn valid_phone(s:&str)->bool{
 s.len()>=9&&s.len()<=16&&s.starts_with('+')&&s.as_bytes()[1..].iter().all(|b|b.is_ascii_digit())&&s.as_bytes()[1]!=b'0'
}
fn contact(v:&Value)->bool{
 let Some(o)=v.as_object()else{return false;};
 if v["backupPhone"]==v["phone"]||!valid(t(v,"name"),1,120)||!valid_phone(t(v,"phone"))||(!t(v,"email").is_empty()&&kepler_identity::contact::normalize_email(t(v,"email")).as_deref()!=Some(t(v,"email")))||(!t(v,"backupPhone").is_empty()&&!valid_phone(t(v,"backupPhone"))){return false;}
 if !o.keys().all(|k|matches!(k.as_str(),"name"|"phone"|"email"|"backupPhone"|"channels"|"notificationConsent")){return false;}
 let Some(channels)=v["channels"].as_array()else{return o.len()==3;}; // Existing clients: no implied consent to messages.
 if channels.is_empty(){return v["notificationConsent"]==false;}
 if v["notificationConsent"]!=true||channels.len()>3{return false;}
 let mut seen=std::collections::BTreeSet::new();
 channels.iter().all(|c|c.as_str().is_some_and(|c|seen.insert(c)&&match c{"sms"|"whatsapp"=>true,"email"=>!t(v,"email").is_empty(),_=>false}))
}
fn traveler(v:&Value)->bool{
 let date=|key|chrono::NaiveDate::parse_from_str(t(v,key),"%Y-%m-%d").ok();
 let today=chrono::DateTime::from_timestamp((js_sys::Date::now()/1000.) as i64,0).map(|d|d.date_naive());
 valid(t(v,"firstName"),1,100)&&valid(t(v,"lastName"),1,100)&&valid(t(v,"passport"),4,24)&&t(v,"passport").bytes().all(|b|b.is_ascii_alphanumeric())&&
 t(v,"nationality").len()==3&&t(v,"nationality").bytes().all(|b|b.is_ascii_uppercase())&&matches!(t(v,"sex"),"M"|"F"|"X")&&
 date("birth").zip(today).is_some_and(|(b,t)|b<=t)&&date("expiry").zip(today).is_some_and(|(e,t)|e>=t)&&date("birth").zip(date("expiry")).is_some_and(|(b,e)|b<e)&&v["verified"]==true&&v.as_object().is_some_and(|o|o.keys().all(|k|matches!(k.as_str(),"firstName"|"lastName"|"passport"|"nationality"|"sex"|"birth"|"expiry"|"verified"|"issuingCountry"|"issueDate"|"placeOfBirth")))&&
 (t(v,"issuingCountry").is_empty()||(t(v,"issuingCountry").len()==3&&t(v,"issuingCountry").bytes().all(|b|b.is_ascii_uppercase())))&&
 (t(v,"issueDate").is_empty()||date("issueDate").zip(date("expiry")).is_some_and(|(i,e)|i<e)&&date("issueDate").zip(today).is_some_and(|(i,d)|i<=d)&&date("issueDate").zip(date("birth")).is_some_and(|(i,b)|i>=b))&&valid(t(v,"placeOfBirth"),0,120)
}
async fn detail(db:&D1Database,env:&Env,a:&[&str],s:&Value)->Result<Response>{
 let rows=query(db,crate::sale_privacy::TRAVELERS,a)?.all().await?.results::<Value>()?;
 let mut values=Vec::new();
 for row in rows{let slot=row["slot"].as_i64().unwrap_or(0);let Some(raw)=crypto::open(env,&aad(s,&format!("traveler:{slot}")),t(&row,"data")).await else{return fail(503,"DOCUMENT_VAULT_UNAVAILABLE")};
 let Ok(data)=serde_json::from_str::<Value>(&raw)else{return fail(503,"DOCUMENT_VAULT_UNAVAILABLE")};let readable=row["readable"]==1;
 values.push(json!({"slot":slot,"fields":data,"hasDocument":readable && row["attached"]==1,
  "pdfVersion":if readable {&row["latest"]} else {&Value::Null},
  "verifiedAt":row["verified"],"scansExpireAt":row["expires"],"scansQuarantined":row["quarantine"]==1}));}
 let c=if let Some(v)=s["contact"].as_str(){let Some(raw)=crypto::open(env,&aad(s,"contact"),v).await else{return fail(503,"DOCUMENT_VAULT_UNAVAILABLE")};let Ok(value)=serde_json::from_str::<Value>(&raw)else{return fail(503,"DOCUMENT_VAULT_UNAVAILABLE")};value}else{Value::Null};
 let inventory=crate::sale_inventory::detail(db,a).await?;
 let portal=crate::sale_portal::snapshot(db,env,a).await?;
 // Discard a read if another device changed it, or the session/role was revoked during decryption.
 let Some(current)=owned(db,a).await?else{return fail(403,"ACCESS_DENIED")};if current["revision"]!=s["revision"]{return fail(409,"SALE_CHANGED");}
 output(json!({"ok":true,"sale":summary(s),"contact":c,"travelers":values,"inventory":inventory,"portal":portal}))
}
pub async fn dispatch(db:&D1Database,env:&Env,h:&str,d:&str,org:&str,parts:&[&str],mut req:Request)->Result<Response>{
 let method=req.method().to_string();
 // Unchanged lists only pay for a single scoped revision lookup.
 if method=="GET" {
    let access=[h,d,org];
    match parts {
     [id] | [id,"status"] if uuid(id) && id.to_ascii_lowercase().starts_with(sandbox::PREFIX) => {
       let Some(clock)=crate::sale_workspace::clock(db,&access).await? else{return fail(403,"ACCESS_DENIED")};
       if clock["hasSandbox"]==1 {
           let sale=id.to_ascii_lowercase();
           if let Some(answer)=sandbox::get(db,&[h,d,org,&sale],parts.len()==2).await?{return Ok(answer);}
       }
       // Old production records can legitimately share the reserved prefix.
     }
     ["clock"]=>{
       let Some(row)=crate::sale_workspace::clock(db,&access).await? else{return fail(403,"ACCESS_DENIED")};
       return output(json!({"ok":true,"revision":row["revision"]}));
     }
     ["clients",page,rest @ ..] if rest.len()<=1=>{
       return crate::sale_workspace::clients(db,env,&access,page,rest.first().copied()).await;
     }
     _=>{}
    }
 }
 if let [id,"status"]=parts{
  if method=="GET"&&uuid(id){
   let id=id.to_ascii_lowercase();
   let Some(row)=query(db,STATUS,&[h,d,org,&id])?.first::<Value>(None).await?else{return fail(403,"ACCESS_DENIED")};
   if row["id"].is_null(){return fail(404,"SALE_NOT_FOUND");}
   let inventory=if row["state"]=="draft"{crate::sale_inventory::detail(db,&[h,d,org,&id]).await?}else{None};
   return output(json!({"ok":true,"sale":summary(&row),"inventory":inventory}));
  }
 }
 if query(db,ACCESS,&[h,d,org])?.first::<Value>(None).await?.is_none(){return fail(403,"ACCESS_DENIED");}
 if method=="GET" && parts==["inventory"] {return crate::sale_inventory::list(db,&[h,d,org]).await;}
 if parts.is_empty()&&method=="GET"{
 let Some(clock)=crate::sale_workspace::clock(db,&[h,d,org]).await? else{return fail(403,"ACCESS_DENIED")};
 let isolated=if clock["hasSandbox"]==1 { include_str!("active_sandbox/list.sql") } else { "" };
 let live=format!("SELECT s.id,s.group_id,s.title,
  CASE WHEN s.state='reserved' THEN EXISTS(
    SELECT 1 FROM kb_connect_invite i
    WHERE i.org=s.org AND i.sale=s.id AND i.actor=s.actor AND i.revoked IS NULL AND i.claimed IS NULL AND i.expires>unixepoch()
    AND EXISTS(SELECT 1 FROM kb_delivery_issue d WHERE d.org=s.org AND d.sale=s.id AND d.invite=i.id)
  ) ELSE 0 END delivery_attention,s.category,s.party,s.unit_minor,s.revision,s.state,s.start_day,s.changed,s.contact IS NOT NULL AS has_contact,f.paid AS cash_paid,f.total-f.paid AS cash_due,coalesce(f.reductionMinor,0) AS reductionMinor,(SELECT e.amount FROM kb_fin_event e WHERE e.org=s.org AND e.id=f.request_id) AS cash_requested,NULL AS mode,NULL AS phase FROM kb_active_sale s LEFT JOIN kb_collection_balance f ON f.org=s.org AND f.id=s.id WHERE s.org=?3 AND {OWN}");
 let rows=query(db,&format!("SELECT * FROM ({live} {isolated}) ORDER BY CASE WHEN state='draft' THEN 0 ELSE 1 END,changed DESC,id LIMIT 201"),&[h,d,org])?.all().await?.results::<Value>()?;
 return output(json!({"ok":true,"revision":clock["revision"],"items":rows.iter().take(200).map(summary).collect::<Vec<_>>(),"more":rows.len()>200}));}
 let sandbox_request=matches!(parts,["sandbox"]|[_,"sandbox"]);
 let limit=if sandbox_request{1024}else if method=="PUT"&&matches!(parts,[_, "travelers",_]){2_000_000}else{350000};
 let body=if method=="GET"{Value::Null}else{if req.headers().get("content-length")?.and_then(|v|v.parse::<usize>().ok()).is_some_and(|v|v>limit){return fail(413,"TOO_LARGE");}
 let bytes=req.bytes().await?;if bytes.len()>limit{return fail(413,"TOO_LARGE");}let Ok(value)=serde_json::from_slice::<Value>(&bytes)else{return fail(400,"INVALID_JSON")};value};
 if sandbox_request {
    if !crate::sale_workspace::clock(db,&[h,d,org]).await?.is_some_and(|c|c["hasSandbox"]==1){
        return fail(503,"SANDBOX_UNAVAILABLE");
    }
    return match parts {
        ["sandbox"] if method=="POST"=>sandbox::create(db,&[h,d,org],&body).await,
        [id,"sandbox"] if method=="PUT"&&uuid(id)&&id.to_ascii_lowercase().starts_with(sandbox::PREFIX)=>{
            sandbox::mutate(db,&[h,d,org,&id.to_ascii_lowercase()],&body).await
        }
        _=>fail(404,"NOT_FOUND")
    };
 }
 if parts.is_empty()&&method=="POST"{
 let id=t(&body,"id").to_ascii_lowercase();let gid=t(&body,"groupID").to_ascii_uppercase();
 let Some(party)=body["party"].as_i64().filter(|n|(1..=20).contains(n))else{return fail(422,"INVALID_PARTY")};
 let Some(rev)=body["groupRevision"].as_i64().filter(|n|*n>0)else{return fail(422,"INVALID_GROUP")};
 if !uuid(&id)||!uuid(&gid){return fail(422,"INVALID_ID");}let a=[h,d,org,id.as_str()];
 if let Some(existing)=owned(db,&a).await?{if existing["group_id"]==gid&&existing["group_revision"]==rev&&existing["party"]==party{return detail(db,env,&a,&existing).await;}return fail(409,"SALE_CHANGED");}
 if id.starts_with(sandbox::PREFIX){return fail(409,"SALE_CHANGED");}
 let Some(row)=query(db,"SELECT payload,revision FROM kb_planning WHERE org=?1 AND kind='departure' AND id=?2",&[org,&gid])?.first::<Value>(None).await?else{return fail(404,"GROUP_NOT_FOUND")};
 let Ok(mut p)=serde_json::from_str::<Value>(t(&row,"payload"))else{return fail(503,"GROUP_UNAVAILABLE")};
 let Some(start)=day(&p["startDate"])else{return fail(422,"INVALID_GROUP")};let Some(end)=day(&p["endDate"])else{return fail(422,"INVALID_GROUP")};let Some(deadline)=day(&p["salesDeadline"])else{return fail(422,"INVALID_GROUP")};
 let today=((js_sys::Date::now()+10800000.)/86400000.).floor() as i64;
 p["startDay"]=json!(start);p["endDay"]=json!(end);p["deadlineDay"]=json!(deadline);
 let Some(unit)=price(t(&p,"targetPrice"))else{return fail(422,"INVALID_PRICE")};
 let Some(cap)=p["maximum"].as_i64().filter(|n|*n>=party&&*n<=1000)else{return fail(422,"CAPACITY")};
 if p["product"]["currency"]!="USD"||p["archived"]!=false||p["directSales"]!=true||deadline<today||start<today||row["revision"]!=rev||
 !crate::operator_boundary::departure(&p,today).ok().is_some_and(|v|v["readyForReview"]==true){return fail(422,"GROUP_NOT_READY");}
 query(db,CREATE,&[h,d,org,&id,&gid,&rev.to_string(),t(&p["product"],"id"),t(&p,"name"),t(&p["product"],"category"),&start.to_string(),&deadline.to_string(),&party.to_string(),&unit.to_string(),&cap.to_string()])?.run().await?;
 let Some(s)=owned(db,&a).await?else{return fail(409,"SALE_CHANGED_OR_CAPACITY")};
 if s["group_id"]!=gid||s["group_revision"]!=rev||s["party"]!=party{return fail(409,"SALE_CHANGED");}
 return detail(db,env,&a,&s).await;
 }
 let Some((id,rest))=parts.split_first()else{return fail(404,"NOT_FOUND")};if !uuid(id){return fail(404,"NOT_FOUND");}let id=id.to_ascii_lowercase();let a=[h,d,org,id.as_str()];
 if rest.is_empty() || rest.first()==Some(&"travelers") {crate::sale_privacy::on_access(db,&a).await?;}
 let Some(s)=owned(db,&a).await?else{return fail(404,"SALE_NOT_FOUND")};
 if method=="GET"&&rest.is_empty(){return detail(db,env,&a,&s).await;}
 if method=="PUT" && rest==["portal"] {
    if let Some(error)=crate::sale_portal::write(db,env,&a,&s,&body).await?{return Ok(error);}
    let Some(fresh)=owned(db,&a).await?else{return fail(403,"ACCESS_DENIED")};
    return detail(db,env,&a,&fresh).await;
 }
 if rest.first()==Some(&"connect") && rest!=["connect","revoke"] && !crate::sale_portal::can_finish(db,&a).await? {
    return fail(409,"PORTAL_CHECK_REQUIRED");
 }
 if rest.first()==Some(&"payment"){return crate::active_sale_pay::dispatch(db,env,&a,&s,&rest[1..],&method,&body).await;}
 if rest.first()==Some(&"connect"){return crate::active_sale_connect::dispatch(db,env,&a,&s,&rest[1..],&method,&body).await;}
 if let ["travelers",slot,"erase-scans"]=rest{
  if method!="PUT" { return fail(404,"NOT_FOUND"); }
  let Some(slot)=slot.parse::<i64>().ok().filter(|n|(1..=20).contains(n))else{return fail(422,"INVALID_SLOT")};
  let Some(rev)=body["expectedRevision"].as_i64().filter(|r|Some(*r)==s["revision"].as_i64())else{return fail(409,"SALE_CHANGED")};
  if !body.as_object().is_some_and(|v|v.len()==1){return fail(422,"INVALID_REQUEST");}
  let written=query(db,crate::sale_privacy::ERASE,&[h,d,org,&id,&rev.to_string(),&slot.to_string()])?.first::<Value>(None).await?;
  if written.is_none(){return fail(409,"SALE_CHANGED_OR_SCANS_REMOVED");}
  let Some(current)=owned(db,&a).await?else{return fail(403,"ACCESS_DENIED")};
  return detail(db,env,&a,&current).await;
 }
 if let ["travelers",slot,"pdf",tail @ ..]=rest{
  if method!="GET"||tail.len()>1{return fail(404,"NOT_FOUND");}
  let Some(slot)=slot.parse::<i64>().ok().filter(|n|(1..=20).contains(n))else{return fail(422,"INVALID_SLOT")};
  let version=if let Some(v)=tail.first(){let Some(v)=v.parse::<i64>().ok().filter(|n|*n>0)else{return fail(422,"INVALID_VERSION")};v}else{0};
  let row=query(db,&format!("SELECT p.version,p.ciphertext,p.byte_count,p.digest,p.page_count FROM kb_active_pdf p JOIN kb_scan_lease l ON l.org=p.org AND l.sale=p.sale AND l.slot=p.slot AND l.quarantined=0 AND l.expires>unixepoch() JOIN kb_active_sale s ON s.org=p.org AND s.id=p.sale WHERE s.state<>'cancelled' AND s.org=?3 AND s.id=?4 AND p.slot=CAST(?5 AS INTEGER) AND (CAST(?6 AS INTEGER)=0 OR p.version=CAST(?6 AS INTEGER)) AND {OWN} ORDER BY p.version DESC LIMIT 1"),&[h,d,org,&id,&slot.to_string(),&version.to_string()])?.first::<Value>(None).await?;
  let Some(row)=row else{return fail(404,"DOCUMENT_NOT_FOUND")};let version=row["version"].as_i64().unwrap_or(0);
  let Some(pdf)=crypto::open_pdf(env,&aad(&s,&format!("pdf:{slot}:{version}")),t(&row,"ciphertext")).await else{return fail(503,"DOCUMENT_VAULT_UNAVAILABLE")};
  let encoded=crate::active_sale_pdf::encode(&pdf);if pdf.len() as i64!=row["byte_count"].as_i64().unwrap_or(0)||kepler_identity::sha256_hex(&encoded)!=t(&row,"digest"){return fail(503,"DOCUMENT_VAULT_UNAVAILABLE");}
  if !crate::sale_privacy::still_readable(db,&a,slot,&s).await?{return fail(404,"DOCUMENT_NOT_FOUND");}return output(json!({"ok":true,"pdf":encoded,"version":version,"pages":row["page_count"]}));
 }
 if let ["travelers",slot,"pdf-versions"]=rest{
  if method!="GET"{return fail(404,"NOT_FOUND");}let Some(slot)=slot.parse::<i64>().ok().filter(|n|(1..=20).contains(n))else{return fail(422,"INVALID_SLOT")};
  let rows=query(db,&format!("SELECT p.version,p.page_count AS pages,p.created FROM kb_active_pdf p JOIN kb_scan_lease l ON l.org=p.org AND l.sale=p.sale AND l.slot=p.slot AND l.quarantined=0 AND l.expires>unixepoch() JOIN kb_active_sale s ON s.org=p.org AND s.id=p.sale WHERE s.state<>'cancelled' AND s.org=?3 AND s.id=?4 AND p.slot=CAST(?5 AS INTEGER) AND {OWN} ORDER BY p.version DESC LIMIT 25"),&[h,d,org,&id,&slot.to_string()])?.all().await?.results::<Value>()?;
  return output(json!({"ok":true,"items":rows}));
 }
 if let ["travelers",slot,"document"]=rest{if method!="GET"{return fail(404,"NOT_FOUND");}let Some(slot)=slot.parse::<i64>().ok().filter(|n|(1..=20).contains(n))else{return fail(422,"INVALID_SLOT")};
 let row=query(db,&format!("SELECT t.document FROM kb_active_traveler t JOIN kb_scan_lease l ON l.org=t.org AND l.sale=t.sale AND l.slot=t.slot AND l.quarantined=0 AND l.expires>unixepoch() JOIN kb_active_sale s ON s.org=t.org AND s.id=t.sale WHERE s.state<>'cancelled' AND s.org=?3 AND s.id=?4 AND t.slot=CAST(?5 AS INTEGER) AND {OWN}"),&[h,d,org,&id,&slot.to_string()])?.first::<Value>(None).await?;
 let Some(cipher)=row.as_ref().and_then(|v|v["document"].as_str())else{return fail(404,"DOCUMENT_NOT_FOUND")};
 let Some(data)=crypto::open(env,&aad(&s,&format!("document:{slot}")),cipher).await else{return fail(503,"DOCUMENT_VAULT_UNAVAILABLE")};if !crate::sale_privacy::still_readable(db,&a,slot,&s).await?{return fail(404,"DOCUMENT_NOT_FOUND");}return output(json!({"ok":true,"jpeg":data}));}
 if method!="PUT"||s["state"]!="draft"{return fail(409,"SALE_LOCKED");}
 let Some(rev)=body["expectedRevision"].as_i64().filter(|r|Some(*r)==s["revision"].as_i64())else{return fail(409,"SALE_CHANGED")};let rev=rev.to_string();
 if rest==["hold"] {
    if !crate::sale_inventory::renew(db,&[h,d,org,&id,&rev]).await? {return fail(409,"HOLD_UNAVAILABLE");}
    let Some(current)=owned(db,&a).await?else{return fail(403,"ACCESS_DENIED")};
    return detail(db,env,&a,&current).await;
 }
 let result=match rest{
 ["contact"]=>{if !contact(&body["contact"]){return fail(422,"INVALID_CONTACT");}let Some(enc)=crypto::seal(env,&aad(&s,"contact"),&body["contact"].to_string()).await else{return fail(503,"DOCUMENT_VAULT_UNAVAILABLE")};
 query(db,&format!("UPDATE kb_active_sale AS s SET contact=?6,revision=revision+1,changed=unixepoch() WHERE s.org=?3 AND s.id=?4 AND s.revision=CAST(?5 AS INTEGER) AND s.state='draft' AND {OWN} RETURNING id"),&[h,d,org,&id,&rev,&enc])?.first::<Value>(None).await?},
 ["travelers",slot]=>{let Ok(slot)=slot.parse::<i64>()else{return fail(422,"INVALID_SLOT")};if body["consent"]!=true||!traveler(&body["fields"]){return fail(422,"INVALID_TRAVELER");}
 let expiry=chrono::NaiveDate::parse_from_str(t(&body["fields"],"expiry"),"%Y-%m-%d").ok().map(|d|d.signed_duration_since(chrono::NaiveDate::from_ymd_opt(1970,1,1).unwrap()).num_days());if expiry.zip(s["start_day"].as_i64()).map_or(true,|(e,start)|e<start){return fail(422,"INVALID_TRAVELER");}
 if let Some(rejected)=crate::sale_privacy::validate(db,env,&a,&s,slot,&body).await?{return Ok(rejected);}
 let Some(enc)=crypto::seal(env,&aad(&s,&format!("traveler:{slot}")),&body["fields"].to_string()).await else{return fail(503,"DOCUMENT_VAULT_UNAVAILABLE")};
 let image=if let Some(jpeg)=body["jpeg"].as_str(){if !crypto::jpeg(jpeg)||crate::active_sale_pdf::decode(jpeg,255000).and_then(|raw|crate::active_sale_pdf::build(&[raw])).is_none(){return fail(422,"INVALID_DOCUMENT");}let Some(enc)=crypto::seal(env,&aad(&s,&format!("document:{slot}")),jpeg).await else{return fail(503,"DOCUMENT_VAULT_UNAVAILABLE")};enc}else{String::new()};
 let kind=if body["pages"].is_array(){"pdf"}else if image.is_empty(){"manual"}else{"jpeg"};
 let days=if kind=="manual"{0}else{body["retentionDays"].as_i64().unwrap_or(0)};
 let review=query(db,crate::sale_privacy::REVIEW,&[org,&id,&slot.to_string(),&rev,&enc,kind,&days.to_string()])?;
 if let Some(pages)=body["pages"].as_array(){
  if !(1..=4).contains(&pages.len())||!image.is_empty(){return fail(422,"INVALID_DOCUMENT");}
  let Some(images)=pages.iter().map(|p|crate::active_sale_pdf::decode(p.as_str()?,crate::active_sale_pdf::MAX_PAGE)).collect::<Option<Vec<_>>>()else{return fail(422,"INVALID_DOCUMENT");};
  let Some(pdf)=crate::active_sale_pdf::build(&images)else{return fail(422,"INVALID_DOCUMENT");};
  let version=s["revision"].as_i64().unwrap_or(0)+1;let digest=kepler_identity::sha256_hex(&crate::active_sale_pdf::encode(&pdf));
  let Some(cipher)=crypto::seal_pdf(env,&aad(&s,&format!("pdf:{slot}:{version}")),&pdf).await else{return fail(503,"DOCUMENT_VAULT_UNAVAILABLE")};
  // Shared CAS predicate + transaction: a PDF version and its reviewed fields commit together.
  let sql=format!("INSERT INTO kb_active_pdf(org,sale,slot,version,page_count,byte_count,digest,ciphertext) SELECT s.org,s.id,CAST(?6 AS INTEGER),s.revision+1,CAST(?7 AS INTEGER),CAST(?8 AS INTEGER),?9,?10 FROM kb_active_sale s WHERE s.org=?3 AND s.id=?4 AND s.revision=CAST(?5 AS INTEGER) AND s.state='draft' AND CAST(?6 AS INTEGER) BETWEEN 1 AND s.party AND {OWN} AND (SELECT count(*) FROM kb_active_pdf p WHERE p.org=s.org AND p.sale=s.id AND p.slot=CAST(?6 AS INTEGER))<25 RETURNING version");
  // If the version limit is reached the traveler must not change either.
  let guarded=TRAVELER.replace(" ON CONFLICT(org,sale,slot)", " AND EXISTS(SELECT 1 FROM kb_active_pdf p WHERE p.org=s.org AND p.sale=s.id AND p.slot=CAST(?6 AS INTEGER) AND p.version=s.revision+1) ON CONFLICT(org,sale,slot)");
  let results=db.batch(vec![query(db,&sql,&[h,d,org,&id,&rev,&slot.to_string(),&pages.len().to_string(),&pdf.len().to_string(),&digest,&cipher])?,query(db,&guarded,&[h,d,org,&id,&rev,&slot.to_string(),&enc,""]) ?,review]).await?;
  if results.len()!=3||results[0].results::<Value>()?.len()!=1||results[1].results::<Value>()?.len()!=1||results[2].results::<Value>()?.len()!=1{return fail(409,"SALE_CHANGED_OR_DOCUMENT_LIMIT");}
  Some(json!({"slot":slot}))
 }else{
  let results=db.batch(vec![query(db,TRAVELER,&[h,d,org,&id,&rev,&slot.to_string(),&enc,&image])?,review]).await?;
  if results.len()!=2||results[0].results::<Value>()?.len()!=1||results[1].results::<Value>()?.len()!=1{return fail(409,"SALE_CHANGED");}
  Some(json!({"slot":slot}))
 }},
 ["reserve"]=>{
    if !crate::sale_portal::can_reserve(db,&a).await? {return fail(409,"PORTAL_CHECK_REQUIRED");}
    let Some(cipher)=s["contact"].as_str() else {return fail(422,"CONTACT_REQUIRED")};
    let Some(plain)=crypto::open(env,&aad(&s,"contact"),cipher).await else{return fail(503,"DOCUMENT_VAULT_UNAVAILABLE")};
    let Ok(contact)=serde_json::from_str::<Value>(&plain) else{return fail(503,"DOCUMENT_VAULT_UNAVAILABLE")};
    if !valid_phone(t(&contact,"backupPhone")) || contact["backupPhone"]==contact["phone"] {
        return fail(422,"BACKUP_CONTACT_REQUIRED");
    }
    // A form change between this read and RESERVE bumps the parent revision.
    // A legacy row without an explicit review must be re-confirmed first.
    let forms=query(db,"SELECT count(*) AS reviewed FROM kb_active_traveler t
       JOIN kb_scan_event e ON e.org=t.org AND e.sale=t.sale AND e.slot=t.slot
         AND e.kind='verified' AND e.revision=t.revision
       WHERE t.org=?1 AND t.sale=?2",&[org,&id])?.first::<Value>(None).await?;
    if !forms.is_some_and(|row|row["reviewed"]==s["party"]){return fail(422,"INVALID_TRAVELER");}
    query(db,RESERVE,&[h,d,org,&id,&rev])?.first::<Value>(None).await?
 },
 ["cancel"]=>query(db,&format!("UPDATE kb_active_sale AS s SET state='cancelled',contact=NULL,revision=revision+1,changed=unixepoch() WHERE s.org=?3 AND s.id=?4 AND s.revision=CAST(?5 AS INTEGER) AND s.state='draft' AND {OWN} RETURNING id"),&[h,d,org,&id,&rev])?.first::<Value>(None).await?,
 _=>return fail(404,"NOT_FOUND")};
 if result.is_none(){return fail(409,"SALE_CHANGED_OR_CAPACITY");}let Some(s)=owned(db,&a).await?else{return fail(403,"ACCESS_DENIED")};detail(db,env,&a,&s).await
}
