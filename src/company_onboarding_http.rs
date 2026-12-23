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
pub const LIST:&str="SELECT o.id,o.name,o.slug,o.version,CASE WHEN EXISTS(SELECT 1 FROM kb_draft b WHERE b.org=o.id AND json_type(b.payload,'$.workspace')='object') THEN 1 ELSE 0 END AS workspaceReady,s.verification AS legal,a.role FROM kb_native_access a JOIN kb_org o ON o.id=a.org JOIN kb_native_org_status s ON s.id=o.id WHERE a.hash=?1 AND a.device=?2 ORDER BY o.id LIMIT 501";
pub const CREATE:&str="INSERT INTO kb_org(id,owner,request_key,initial_hash,name,slug) SELECT ?3,uid,?4,?5,?6,?7 FROM kb_native_actor a WHERE hash=?1 AND device=?2 AND ((NOT EXISTS(SELECT 1 FROM kb_org WHERE owner=a.uid) AND NOT EXISTS(SELECT 1 FROM kb_invitation WHERE member=a.uid AND revoked IS NULL)) OR EXISTS(SELECT 1 FROM kb_org WHERE owner=a.uid AND request_key=?4 AND initial_hash=?5)) ON CONFLICT(owner,request_key) DO UPDATE SET request_key=excluded.request_key WHERE initial_hash=excluded.initial_hash AND legal!='suspended' ON CONFLICT DO NOTHING RETURNING id,name,slug,version";
pub const ROLE:&str="SELECT role FROM kb_native_access WHERE hash=?1 AND device=?2 AND org=?3";
pub const EDIT:&str="UPDATE OR IGNORE kb_org SET name=?4,slug=?5,version=version+1,legal=CASE WHEN legal='verified' AND (name<>?4 OR slug<>?5) THEN 'unverified' ELSE legal END WHERE id=?3 AND version=?6 AND (slug=?5 OR NOT EXISTS(SELECT 1 FROM kb_draft WHERE org=?3 AND json_type(payload,'$.workspace')='object')) AND id IN (SELECT org FROM kb_native_access WHERE hash=?1 AND device=?2 AND role IN ('owner','admin')) RETURNING id,name,slug,version";
pub const TEAM:&str="SELECT id,recipient,role,member,expiry,version FROM kb_invitation WHERE org=?3 AND revoked IS NULL AND org IN(SELECT org FROM kb_native_access WHERE hash=?1 AND device=?2 AND role='owner') ORDER BY id LIMIT 501";
pub const DRAFT:&str="SELECT version,payload FROM kb_draft WHERE org=?3 AND org IN(SELECT org FROM kb_native_access WHERE hash=?1 AND device=?2 AND role='owner')";
pub const SAVE:&str="INSERT INTO kb_draft(org,payload,version) SELECT org,?4,1 FROM kb_native_access WHERE hash=?1 AND device=?2 AND org=?3 AND role='owner' AND (CAST(?5 AS INTEGER)=0 OR EXISTS(SELECT 1 FROM kb_draft WHERE org=?3 AND version=?5)) ON CONFLICT(org) DO UPDATE SET payload=CASE WHEN json_type(kb_draft.payload,'$.workspace')='object' THEN json_set(excluded.payload,'$.workspace',json_extract(kb_draft.payload,'$.workspace')) ELSE excluded.payload END,version=version+1 WHERE version=?5 RETURNING version";
pub const INVITE:&str="INSERT OR IGNORE INTO kb_invitation(id,org,recipient,digest,role,expiry) SELECT ?4,org,?5,?6,?7,unixepoch()+86400 FROM kb_native_access WHERE hash=?1 AND device=?2 AND org=?3 AND role='owner' AND email<>?5 AND NOT EXISTS(SELECT 1 FROM kb_invitation i JOIN kb_people p ON p.uid=i.member JOIN iumrah_client_account_emails m ON p.pid=m.pilgrim_id WHERE i.org=?3 AND i.revoked IS NULL AND m.email_normalized=?5) AND (SELECT count(*) FROM kb_invitation WHERE org=?3 AND revoked IS NULL AND (expiry>unixepoch() OR member IS NOT NULL))<500 ON CONFLICT(org,recipient) WHERE member IS NULL AND revoked IS NULL DO UPDATE SET id=excluded.id,digest=excluded.digest,role=excluded.role,expiry=excluded.expiry,version=1 WHERE kb_invitation.expiry<=unixepoch() RETURNING id,role,expiry,version";
pub const ACCEPT:&str="UPDATE OR IGNORE kb_invitation SET member=a.uid,version=version+1 FROM kb_native_actor a WHERE a.hash=?1 AND a.device=?2 AND (recipient=a.email OR recipient LIKE 'code:%') AND digest=?3 AND member IS NULL AND revoked IS NULL AND expiry>unixepoch() AND NOT EXISTS(SELECT 1 FROM kb_org WHERE owner=a.uid) AND NOT EXISTS(SELECT 1 FROM kb_invitation j WHERE j.member=a.uid AND j.revoked IS NULL) AND org IN(SELECT id FROM kb_org WHERE legal!='suspended') RETURNING id,org,role,version";
pub const ACCEPTED:&str="SELECT i.id,i.org,i.role,i.version FROM kb_invitation i JOIN kb_native_actor a ON a.uid=i.member JOIN kb_org o ON o.id=i.org WHERE a.hash=?1 AND a.device=?2 AND (a.email=i.recipient OR i.recipient LIKE 'code:%') AND i.digest=?3 AND i.revoked IS NULL AND o.legal!='suspended'";
pub const CHANGE:&str="UPDATE kb_invitation SET role=?6,version=version+1 WHERE org=?3 AND id=?4 AND version=?5 AND member IS NOT NULL AND revoked IS NULL AND org IN(SELECT org FROM kb_native_access WHERE hash=?1 AND device=?2 AND role='owner') RETURNING id,role,version";
pub const REVOKE:&str="UPDATE kb_invitation SET revoked=unixepoch(),version=version+1 WHERE org=?3 AND id=?4 AND version=?5 AND revoked IS NULL AND org IN(SELECT org FROM kb_native_access WHERE hash=?1 AND device=?2 AND role='owner') RETURNING id,version";

// Workspace profile is additive JSON in the existing versioned draft. No DDL
// or change to the release migration allowlist is necessary.
pub const INIT_WORKSPACE:&str="INSERT INTO kb_draft(org,payload,version) SELECT o.id,?6,1 FROM kb_org o JOIN kb_native_actor a ON a.uid=o.owner WHERE a.hash=?1 AND a.device=?2 AND o.request_key=?3 AND o.initial_hash=?4 AND o.slug=?5 AND o.legal!='suspended' ON CONFLICT(org) DO NOTHING";
pub const WORKSPACE_RECEIPT:&str="SELECT o.id,o.name,o.slug,o.version FROM kb_org o JOIN kb_native_actor a ON a.uid=o.owner JOIN kb_draft b ON b.org=o.id WHERE a.hash=?1 AND a.device=?2 AND o.request_key=?3 AND o.initial_hash=?4 AND o.legal!='suspended' AND json_type(b.payload,'$.workspace')='object'";
pub const WORKSPACE:&str="SELECT coalesce(b.version,0) AS version,CASE WHEN json_type(b.payload,'$.workspace')='object' THEN json_object('accent',json_extract(b.payload,'$.workspace.accent'),'logo',json_extract(b.payload,'$.workspace.logo'),'city',json_extract(b.payload,'$.workspace.city'),'country',coalesce(json_extract(b.payload,'$.country'),''),'currency',coalesce(json_extract(b.payload,'$.currency'),''),'email',CASE WHEN a.role='owner' THEN coalesce(json_extract(b.payload,'$.email'),'') ELSE '' END,'phone',CASE WHEN a.role='owner' THEN coalesce(json_extract(b.payload,'$.phone'),'') ELSE '' END) ELSE NULL END AS payload FROM kb_native_access a LEFT JOIN kb_draft b ON b.org=a.org WHERE a.hash=?1 AND a.device=?2 AND a.org=?3";
pub const SAVE_WORKSPACE:&str="INSERT INTO kb_draft(org,payload,version) SELECT o.id,json_set(?4,'$.name',o.name,'$.slug',o.slug),1 FROM kb_native_access a JOIN kb_org o ON o.id=a.org WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role='owner' AND o.slug=?6 AND (CAST(?5 AS INTEGER)=0 OR EXISTS(SELECT 1 FROM kb_draft WHERE org=?3 AND version=?5)) ON CONFLICT(org) DO UPDATE SET payload=json_set(kb_draft.payload,'$.workspace',json_extract(excluded.payload,'$.workspace'),'$.country',json_extract(excluded.payload,'$.country'),'$.currency',json_extract(excluded.payload,'$.currency'),'$.email',json_extract(excluded.payload,'$.email'),'$.phone',json_extract(excluded.payload,'$.phone')),version=kb_draft.version+1 WHERE kb_draft.version=?5 RETURNING version";
pub const INVITE_CODE:&str="INSERT INTO kb_invitation(id,org,recipient,digest,role,expiry) SELECT ?4,org,'code:'||?4,?5,?6,unixepoch()+86400 FROM kb_native_access WHERE hash=?1 AND device=?2 AND org=?3 AND role='owner' AND (SELECT count(*) FROM kb_invitation WHERE org=?3 AND revoked IS NULL AND (expiry>unixepoch() OR member IS NOT NULL))<500 ON CONFLICT DO NOTHING RETURNING id,role,expiry,version";
pub const DOMAIN_AVAILABLE:&str="SELECT NOT EXISTS(SELECT 1 FROM kb_org WHERE slug=?1 COLLATE NOCASE) AS available";

fn domain_label(s:&str)->bool{
    organization_http::profile("domain",s) && !matches!(s,"id"|"root"|"cdn"|"assets"|"static"|"status"|"app"|"www2"|"login"|"payments"|"pay"|"dashboard"|"console"|"docs"|"account"|"accounts"|"help"|"internal"|"dev"|"test"|"staging"|"smtp"|"ftp"|"ns1"|"ns2")
}
fn short_text(v:&str,min:usize,max:usize)->bool{
    (min..=max).contains(&v.trim().chars().count()) && v.len()<=max*4 && !v.chars().any(char::is_control)
}
// Bounded standard base64 PNG generated by the native image encoder. Validate
// alphabet, padding, signature, IHDR and size without a new dependency.
fn valid_logo(s:&str)->bool{
    if s.len()<44 || s.len()>44000 || s.len()%4!=0{return false;}
    let b=s.as_bytes();let pad=b.iter().rev().take_while(|c|**c==b'=').count();
    if pad>2{return false;}
    let val=|c:u8|->Option<u8>{match c{b'A'..=b'Z'=>Some(c-b'A'),b'a'..=b'z'=>Some(c-b'a'+26),b'0'..=b'9'=>Some(c-b'0'+52),b'+'=>Some(62),b'/'=>Some(63),_=>None}};
    if b[..b.len()-pad].iter().any(|c|val(*c).is_none()){return false;}
    if pad==1 && val(b[b.len()-2]).unwrap_or(1)&3!=0{return false;}
    if pad==2 && val(b[b.len()-3]).unwrap_or(1)&15!=0{return false;}
    let mut png=Vec::with_capacity(b.len()/4*3);
    for a in b.chunks_exact(4){
        let (x,y,z,w)=(val(a[0]).unwrap_or(0),val(a[1]).unwrap_or(0),val(a[2]).unwrap_or(0),val(a[3]).unwrap_or(0));
        png.push((x<<2)|(y>>4));
        if a[2]!=b'='{png.push((y<<4)|(z>>2));}
        if a[3]!=b'='{png.push((z<<6)|w);}
    }
    if png.len()<45||png.len()>33000||png[..16]!=[137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82]{return false;}
    let be=|p:&[u8]|u32::from_be_bytes([p[0],p[1],p[2],p[3]]);
    if !(1..=256).contains(&be(&png[16..20]))||!(1..=256).contains(&be(&png[20..24])){return false;}
    // Bound all chunk reads and verify CRCs; do not decompress untrusted data.
    let mut offset=8usize;let mut image_data=false;
    while offset+12<=png.len(){
        let size=be(&png[offset..offset+4]) as usize;
        let Some(end)=offset.checked_add(12).and_then(|n|n.checked_add(size))else{return false;};
        if end>png.len(){return false;}
        let kind=&png[offset+4..offset+8];
        if !kind.iter().all(|c|c.is_ascii_alphabetic()){return false;}
        let mut crc=0xffffffffu32;
        for byte in &png[offset+4..end-4]{
            crc^=u32::from(*byte);
            for _ in 0..8{crc=(crc>>1)^(0xedb88320u32 & (0u32.wrapping_sub(crc&1)));}
        }
        if (!crc)!=be(&png[end-4..end]){return false;}
        if kind==b"IHDR"&&(offset!=8||size!=13){return false;}
        if kind==b"IDAT"&&size>0{image_data=true;}
        if kind==b"IEND"{return size==0&&image_data&&end==png.len();}
        offset=end;
    }
    false
}
fn workspace_payload(v:&Value,name:&str,slug:&str)->Option<Value>{
    if !exact(v,&["country","city","currency","email","phone","accent","logo"]){return None;}
    for k in ["country","city","currency","email","phone","accent","logo"]{if !v[k].is_string(){return None;}}
    let (country,city,currency,email,phone,accent,logo)=(field(v,"country"),field(v,"city"),field(v,"currency"),field(v,"email"),field(v,"phone"),field(v,"accent"),field(v,"logo"));
    if !short_text(country,1,80)||!short_text(city,1,80)||currency.len()!=3||!currency.bytes().all(|b|b.is_ascii_uppercase())||
        email.len()>254||normalize_email(email).is_none()||!short_text(phone,5,40)||
        accent.len()!=7||!accent.starts_with('#')||!accent.as_bytes()[1..].iter().all(|b|b.is_ascii_hexdigit())||!valid_logo(logo){return None;}
    Some(json!({"name":name,"slug":slug,"country":country.trim(),"currency":currency,"email":email,"phone":phone.trim(),"workspace":{"city":city.trim(),"accent":accent.to_ascii_uppercase(),"logo":logo}}))
}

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
            if row["payload"].is_null(){continue;}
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
    let limit=if (parts==["organizations"]&&verb=="POST") || (matches!(parts.as_slice(),["organizations",_,"branding"])&&verb=="PUT"){65536}else{8192};
    let body=if verb=="GET"{Value::Null}else{
        if req.headers().get("content-length")?.and_then(|v|v.parse::<usize>().ok()).is_some_and(|n|n>limit){return fail(413,"TOO_LARGE");}
        let input=req.bytes().await?;if input.len()>limit{return fail(413,"TOO_LARGE");}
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
    if let ["organizations","domain-availability",label]=parts.as_slice(){
        if verb!="GET"||!domain_label(label){return fail(400,"INVALID_DOMAIN");}
        let row=query(&db,DOMAIN_AVAILABLE,&[label])?.first::<Value>(None).await?;
        return Response::from_json(&json!({"ok":true,"available":row.as_ref().and_then(|r|r["available"].as_i64())==Some(1)}));
    }
    if parts==["organizations"]{
        if verb=="GET"{return rows(&db,LIST,&[h,d],false).await;}
        if verb=="POST"{
            let name=field(&body,"name").trim();let slug=field(&body,"slug");let key=field(&body,"requestID");
            if !exact(&body,&["name","slug","requestID","workspace","domainRoot"])||!organization_http::profile(name,slug)||!identifier(key)||key.len()<16{return fail(400,"INVALID_ORGANIZATION");}
            if let Some(value)=body.get("workspace"){
                if !domain_label(slug){return fail(400,"INVALID_DOMAIN");}
                let Some(payload)=workspace_payload(value,name,slug)else{return fail(400,"INVALID_WORKSPACE")};
                let encoded=payload.to_string();
                let digest=sha256_hex(&format!("{name}\n{slug}\n{encoded}"));
                let result=db.batch(vec![
                    query(&db,CREATE,&[h,d,&random()?,key,&digest,name,slug])?,
                    query(&db,INIT_WORKSPACE,&[h,d,key,&digest,slug,&encoded])?,
                    query(&db,WORKSPACE_RECEIPT,&[h,d,key,&digest])?
                ]).await?;
                let rows=result.last().ok_or_else(||Error::RustError("missing workspace receipt".into()))?.results::<Value>()?;
                if rows.len()!=1{return fail(409,"CONFLICT_OR_DENIED");}
                return Response::from_json(&json!({"ok":true,"items":rows}));
            }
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
    if tail==["branding"]&&verb=="GET"{return rows(&db,WORKSPACE,&[h,d,org],true).await;}
    if member!="owner"{return fail(403,"OWNER_REQUIRED");}
    match (verb,tail){
        ("PUT",["branding"])=>{
            let Some(ver)=version(&body,0)else{return fail(400,"INVALID_VERSION")};
            if !exact(&body,&["workspace","version"]){return fail(400,"INVALID_WORKSPACE");}
            let Some(org_row)=query(&db,"SELECT slug FROM kb_org WHERE id=?1",&[org])?.first::<Value>(None).await?else{return fail(404,"NOT_FOUND")};
            if !domain_label(field(&org_row,"slug")){return fail(400,"INVALID_DOMAIN");}
            let Some(payload)=workspace_payload(&body["workspace"],"","")else{return fail(400,"INVALID_WORKSPACE")};
            receipt(&db,SAVE_WORKSPACE,&[h,d,org,&payload.to_string(),&ver,field(&org_row,"slug")],None).await
        },
        ("GET",["team"])=>rows(&db,TEAM,&[h,d,org],false).await,
        ("GET",["draft"])=>rows(&db,DRAFT,&[h,d,org],true).await,
        ("PUT",["draft"])=>{
            let Some(ver)=version(&body,0)else{return fail(400,"INVALID_VERSION")};
            if !exact(&body,&["draft","version"])||!organization_http::valid_draft(&body["draft"]){return fail(400,"INVALID_DRAFT");}
            receipt(&db,SAVE,&[h,d,org,&body["draft"].to_string(),&ver],None).await
        },
        ("POST",["invites"])=>{
            let r=field(&body,"role");
            if exact(&body,&["role"])&&role(r){
                let token=random()?;let digest=sha256_hex(&token);
                return receipt(&db,INVITE_CODE,&[h,d,org,&random()?,&digest,r],Some(token)).await;
            }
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
