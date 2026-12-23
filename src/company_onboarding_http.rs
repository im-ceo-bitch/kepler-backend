//! Native personal-account organization protocol. Reuses kb_people, kb_org,
//! kb_invitation, kb_draft and kb_planning. Never consults staff cookies, legacy
//! step-up leases or the review badge. Every SQL mutation rechecks session/device.
use crate::{business_http::{fail,query},native_business_release as release,organization_http};
use kepler_identity::{contact::normalize_email,random_token,sha256_hex};
use serde_json::{json,Value};
use worker::{D1Database,Env,Error,Request,Response,Result};

pub const IDENTITY:&str="SELECT pid,until_s FROM kb_native_identity WHERE hash=?1 AND device=?2";
pub const PERSON:&str="INSERT INTO kb_people(uid,pid) SELECT ?3,pid FROM kb_native_identity WHERE hash=?1 AND device=?2 ON CONFLICT(pid) DO NOTHING";
pub const ACTOR:&str="SELECT uid,until_s FROM kb_native_actor WHERE hash=?1 AND device=?2";
pub const LIST:&str="SELECT o.id,o.name,o.slug,o.version,s.verification AS legal,a.role FROM kb_native_access a JOIN kb_org o ON o.id=a.org JOIN kb_native_org_status s ON s.id=o.id WHERE a.hash=?1 AND a.device=?2 ORDER BY o.id LIMIT 501";
pub const CREATE:&str="INSERT INTO kb_org(id,owner,request_key,initial_hash,name,slug) SELECT ?3,uid,?4,?5,?6,?7 FROM kb_native_actor WHERE hash=?1 AND device=?2 ON CONFLICT(owner,request_key) DO UPDATE SET request_key=excluded.request_key WHERE initial_hash=excluded.initial_hash AND legal!='suspended' ON CONFLICT DO NOTHING RETURNING id,name,slug,version";
pub const ROLE:&str="SELECT role FROM kb_native_access WHERE hash=?1 AND device=?2 AND org=?3";
pub const EDIT:&str="UPDATE OR IGNORE kb_org SET name=?4,slug=?5,version=version+1,legal=CASE WHEN legal='verified' AND (name<>?4 OR slug<>?5) THEN 'unverified' ELSE legal END WHERE id=?3 AND version=?6 AND id IN (SELECT org FROM kb_native_access WHERE hash=?1 AND device=?2 AND role IN ('owner','admin')) RETURNING id,name,slug,version";
pub const TEAM:&str="SELECT id,recipient,role,member,expiry,version FROM kb_invitation WHERE org=?3 AND revoked IS NULL AND org IN(SELECT org FROM kb_native_access WHERE hash=?1 AND device=?2 AND role='owner') ORDER BY id LIMIT 501";
pub const DRAFT:&str="SELECT version,payload FROM kb_draft WHERE org=?3 AND org IN(SELECT org FROM kb_native_access WHERE hash=?1 AND device=?2 AND role='owner')";
pub const SAVE:&str="INSERT INTO kb_draft(org,payload,version) SELECT org,?4,1 FROM kb_native_access WHERE hash=?1 AND device=?2 AND org=?3 AND role='owner' AND (CAST(?5 AS INTEGER)=0 OR EXISTS(SELECT 1 FROM kb_draft WHERE org=?3 AND version=?5)) ON CONFLICT(org) DO UPDATE SET payload=excluded.payload,version=version+1 WHERE version=?5 RETURNING version";
pub const INVITE:&str="INSERT OR IGNORE INTO kb_invitation(id,org,recipient,digest,role,expiry) SELECT ?4,org,?5,?6,?7,unixepoch()+86400 FROM kb_native_access WHERE hash=?1 AND device=?2 AND org=?3 AND role='owner' AND email<>?5 AND NOT EXISTS(SELECT 1 FROM kb_invitation i JOIN kb_people p ON p.uid=i.member JOIN iumrah_client_account_emails m ON p.pid=m.pilgrim_id WHERE i.org=?3 AND i.revoked IS NULL AND m.email_normalized=?5) AND (SELECT count(*) FROM kb_invitation WHERE org=?3 AND revoked IS NULL AND (expiry>unixepoch() OR member IS NOT NULL))<500 ON CONFLICT(org,recipient) WHERE member IS NULL AND revoked IS NULL DO UPDATE SET id=excluded.id,digest=excluded.digest,role=excluded.role,expiry=excluded.expiry,version=1 WHERE kb_invitation.expiry<=unixepoch() RETURNING id,role,expiry,version";
pub const ACCEPT:&str="UPDATE OR IGNORE kb_invitation SET member=a.uid,version=version+1 FROM kb_native_actor a WHERE a.hash=?1 AND a.device=?2 AND recipient=a.email AND digest=?3 AND member IS NULL AND revoked IS NULL AND expiry>unixepoch() AND org NOT IN(SELECT id FROM kb_org WHERE owner=a.uid) AND org IN(SELECT id FROM kb_org WHERE legal!='suspended') RETURNING id,org,role,version";
pub const ACCEPTED:&str="SELECT i.id,i.org,i.role,i.version FROM kb_invitation i JOIN kb_native_actor a ON a.uid=i.member JOIN kb_org o ON o.id=i.org WHERE a.hash=?1 AND a.device=?2 AND a.email=i.recipient AND i.digest=?3 AND i.revoked IS NULL AND o.legal!='suspended'";
pub const CHANGE:&str="UPDATE kb_invitation SET role=?6,version=version+1 WHERE org=?3 AND id=?4 AND version=?5 AND member IS NOT NULL AND revoked IS NULL AND org IN(SELECT org FROM kb_native_access WHERE hash=?1 AND device=?2 AND role='owner') RETURNING id,role,version";
pub const REVOKE:&str="UPDATE kb_invitation SET revoked=unixepoch(),version=version+1 WHERE org=?3 AND id=?4 AND version=?5 AND revoked IS NULL AND org IN(SELECT org FROM kb_native_access WHERE hash=?1 AND device=?2 AND role='owner') RETURNING id,version";

fn random()->Result<String>{random_token().ok_or_else(||Error::RustError("entropy unavailable".into()))}
fn field<'a>(body:&'a Value,key:&str)->&'a str{body[key].as_str().unwrap_or("")}
fn exact(body:&Value,keys:&[&str])->bool {body.as_object().is_some_and(|v|v.keys().all(|k|keys.contains(&k.as_str())))}
fn identifier(v:&str)->bool{!v.is_empty()&&v.len()<=100&&v.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'-'||c==b'_')}
fn secret(v:&str)->bool{(32..=180).contains(&v.len())&&v.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'-'||c==b'_')}
fn role(v:&str)->bool{matches!(v,"admin"|"operator"|"viewer")}
fn version(body:&Value,min:u64)->Option<String>{body["version"].as_u64().filter(|v|(min..1_000_000_000).contains(v)).map(|v|v.to_string())}
async fn receipt(db:&D1Database,sql:&str,args:&[&str],token:Option<String>)->Result<Response>{
    let rows=query(db,sql,args)?.all().await?.results::<Value>()?;
    if rows.len()!=1{return fail(409,"CONFLICT_OR_DENIED");}
    let mut response=json!({"ok":true,"items":rows});
    if let Some(t)=token{response["invitationToken"]=json!(t);}
    Response::from_json(&response)
}
async fn rows(db:&D1Database,sql:&str,args:&[&str],draft:bool)->Result<Response>{
    let mut rows=query(db,sql,args)?.all().await?.results::<Value>()?;
    if rows.len()>500{return fail(409,"DIRECTORY_LIMIT");}
    if draft{
        for row in &mut rows{
            let Some(raw)=row["payload"].as_str()else{return fail(503,"DRAFT_UNAVAILABLE")};
            let Ok(payload)=serde_json::from_str::<Value>(raw)else{return fail(503,"DRAFT_UNAVAILABLE")};
            row["payload"]=payload;
        }
    }
    Response::from_json(&json!({"ok":true,"items":rows}))
}

pub async fn dispatch(mut req:Request,env:&Env)->Result<Response>{
    if !release::active(env){return fail(503,"BUSINESS_PREVIEW_DISABLED");}
    if !release::origin_allowed(&req)?{return fail(403,"ORIGIN_NOT_ALLOWED");}
    let path=req.path();
    let parts=path.trim_start_matches(organization_http::ROOT).split('/').collect::<Vec<_>>();
    if !parts.iter().all(|v|identifier(v)){return fail(404,"NOT_FOUND");}
    let method=req.method().to_string();
    let verb=method.as_str();
    let Some((hash,device))=release::credentials(&req)?else{return fail(401,"ACCOUNT_REQUIRED")};
    let (h,d)=(hash.as_str(),device.as_str());
    let db=env.d1("HOTELS_DB")?;
    if query(&db,IDENTITY,&[h,d])?.first::<Value>(None).await?.is_none(){return fail(401,"ACCOUNT_SESSION_REQUIRED");}
    if let ["organizations",org,"planning",rest @ ..]=parts.as_slice(){
        return crate::operator_planning_http::dispatch_native(&db,h,d,org,rest,req).await;
    }
    // The old commercial/bridge APIs have not passed the production cutover.
    // Their fixture-only authorization is never reached from this scope.
    if let ["organizations",_,"ops",..]=parts.as_slice(){return fail(503,"COMMERCIAL_MODULE_UNAVAILABLE");}
    let body=if verb=="GET"{Value::Null}else{
        if req.headers().get("content-length")?.and_then(|v|v.parse::<usize>().ok()).is_some_and(|n|n>8192){return fail(413,"TOO_LARGE");}
        let input=req.bytes().await?;if input.len()>8192{return fail(413,"TOO_LARGE");}
        let Ok(value)=serde_json::from_slice::<Value>(&input)else{return fail(400,"INVALID_JSON")};
        if !value.is_object(){return fail(400,"INVALID_JSON");}
        value
    };
    if parts==["access"]&&verb=="POST"{
        if !exact(&body,&[]){return fail(400,"INVALID_ACCESS_REQUEST");}
        query(&db,PERSON,&[h,d,&random()?])?.run().await?;
        let Some(actor)=query(&db,ACTOR,&[h,d])?.first::<Value>(None).await?else{return fail(401,"ACCOUNT_SESSION_REQUIRED")};
        return Response::from_json(&json!({"ok":true,"account":actor}));
    }
    if query(&db,ACTOR,&[h,d])?.first::<Value>(None).await?.is_none(){return fail(403,"PERSONAL_ACCOUNT_REQUIRED");}
    if parts==["organizations"]{
        if verb=="GET"{return rows(&db,LIST,&[h,d],false).await;}
        if verb=="POST"{
            let name=field(&body,"name").trim();let slug=field(&body,"slug");let key=field(&body,"requestID");
            if !exact(&body,&["name","slug","requestID"])||!organization_http::profile(name,slug)||!identifier(key)||key.len()<16{return fail(400,"INVALID_ORGANIZATION");}
            return receipt(&db,CREATE,&[h,d,&random()?,key,&sha256_hex(&format!("{name}\n{slug}")),name,slug],None).await;
        }
    }
    if parts==["accept"]&&verb=="POST"{
        let token=field(&body,"token");
        if !exact(&body,&["token"])||!secret(token){return fail(400,"INVALID_INVITATION");}
        let digest=sha256_hex(token);
        let mut result=query(&db,ACCEPT,&[h,d,&digest])?.all().await?.results::<Value>()?;
        if result.is_empty(){
            // Retry after lost response succeeds only for the original verified
            // recipient, while membership remains active.
            result=query(&db,ACCEPTED,&[h,d,&digest])?.all().await?.results::<Value>()?;
        }
        if result.len()!=1{return fail(409,"INVITATION_UNAVAILABLE");}
        return Response::from_json(&json!({"ok":true,"items":result}));
    }
    let ["organizations",org,tail @ ..]=parts.as_slice()else{return fail(404,"NOT_FOUND")};
    let Some(access)=query(&db,ROLE,&[h,d,org])?.first::<Value>(None).await?else{return fail(403,"ACCESS_DENIED")};
    let member=field(&access,"role");
    if tail.is_empty()&&verb=="PATCH"{
        let name=field(&body,"name").trim();let slug=field(&body,"slug");
        if !matches!(member,"owner"|"admin"){return fail(403,"ACCESS_DENIED");}
        let Some(ver)=version(&body,1)else{return fail(400,"INVALID_VERSION")};
        if !exact(&body,&["name","slug","version"])||!organization_http::profile(name,slug){return fail(400,"INVALID_ORGANIZATION");}
        return receipt(&db,EDIT,&[h,d,org,name,slug,&ver],None).await;
    }
    if member!="owner"{return fail(403,"OWNER_REQUIRED");}
    match (verb,tail){
        ("GET",["team"])=>rows(&db,TEAM,&[h,d,org],false).await,
        ("GET",["draft"])=>rows(&db,DRAFT,&[h,d,org],true).await,
        ("PUT",["draft"])=>{
            let Some(ver)=version(&body,0)else{return fail(400,"INVALID_VERSION")};
            if !exact(&body,&["draft","version"])||!organization_http::valid_draft(&body["draft"]){return fail(400,"INVALID_DRAFT");}
            receipt(&db,SAVE,&[h,d,org,&body["draft"].to_string(),&ver],None).await
        },
        ("POST",["invites"])=>{
            let r=field(&body,"role");
            let Some(email)=normalize_email(field(&body,"email"))else{return fail(400,"INVALID_EMAIL")};
            if !exact(&body,&["email","role"])||!role(r){return fail(400,"INVALID_INVITATION");}
            let token=random()?;let digest=sha256_hex(&token);
            receipt(&db,INVITE,&[h,d,org,&random()?,&email,&digest,r],Some(token)).await
        },
        ("PATCH",["team",id])=>{
            let Some(ver)=version(&body,1)else{return fail(400,"INVALID_VERSION")};
            let r=field(&body,"role");
            if !exact(&body,&["role","version"])||!role(r){return fail(400,"INVALID_ROLE");}
            receipt(&db,CHANGE,&[h,d,org,id,&ver,r],None).await
        },
        ("POST",["team",id,"revoke"])=>{
            let Some(ver)=version(&body,1)else{return fail(400,"INVALID_VERSION")};
            if !exact(&body,&["version"]){return fail(400,"INVALID_VERSION");}
            receipt(&db,REVOKE,&[h,d,org,id,&ver],None).await
        },
        _=>fail(404,"NOT_FOUND")
    }
}
