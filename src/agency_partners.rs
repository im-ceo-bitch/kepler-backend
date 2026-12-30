//! Tenant-private directory. Signed documents stay byte-for-byte intact.
//! Nothing in this API establishes a supplier confirmation or moves money.
use crate::{
    active_sale_crypto as crypto,
    active_sale_http::output,
    active_sale_payment_projection::uuid,
    active_sale_pdf::{decode, encode, MAX_PDF},
    business_http::{fail, query},
};
use serde::Deserialize;
use serde_json::{json, Value};
use worker::{D1Database, Env, Request, Response, Result};

const SNAPSHOT: &str = include_str!("agency_partners/snapshot.sql");
const PARTNER: &str = include_str!("agency_partners/partner.sql");
const IMPORT: &str = include_str!("agency_partners/import.sql");
const TERMS: &str = include_str!("agency_partners/terms.sql");
const PDF: &str = include_str!("agency_partners/pdf.sql");
const ACCESS: &str = "SELECT uid FROM kb_partner_editor WHERE hash=?1 AND device=?2 AND org=?3";
const MAX_BODY: usize = (MAX_PDF + 2) / 3 * 4 + 4096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Partner {
    name: String,
    contact: String,
    kind: String,
    revision: u32,
    archived: bool,
}

fn label(s: &str, characters: usize, bytes: usize) -> bool {
    s.trim() == s && s.len() <= bytes && s.chars().count() <= characters &&
        !s.chars().any(char::is_control)
}

impl Partner {
    fn valid(&self) -> bool {
        !self.name.is_empty() && label(&self.name,120,300) && label(&self.contact,180,400)
            && matches!(self.kind.as_str(),"flight"|"hotel"|"transfer"|"meal"|"guide"|"visa"|"ziyarat"|"other")
            && (self.revision > 0 || !self.archived)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all="camelCase")]
struct Terms {
    partner_revision: u32,
    revision: u32,
    number: String,
    kind: String,
    start_day: u32,
    end_day: u32,
    payment_days: u32,
    release_days: u32,
    tariff_minor: u64,
    currency: String,
    unit: String,
    quota: u32,
    archived: bool,
}

impl Terms {
    fn valid(&self) -> bool {
        self.partner_revision > 0 && (self.revision > 0 || !self.archived)
            && !self.number.is_empty() && label(&self.number,80,180)
            && self.start_day <= self.end_day && self.end_day <= 47_846
            && self.payment_days <= 3650 && self.release_days <= 3650
            && (1..=1_000_000_000_000).contains(&self.tariff_minor)
            && matches!(self.currency.as_str(),"USD"|"UZS"|"EUR"|"SAR")
            && matches!(self.unit.as_str(),"person"|"room_night"|"group")
            && match self.kind.as_str() {
                "price" => self.release_days==0 && self.quota==0,
                "quota"|"guarantee" => (1..=100_000).contains(&self.quota),
                _=>false,
            }
    }
}

// Format gate for the unchanged signed original. Never render or execute it
// on the server. The native viewer also requires a readable PDF document.
pub(crate) fn pdf_envelope(b:&[u8])->bool {
    (32..=MAX_PDF).contains(&b.len()) &&
    (b.starts_with(b"%PDF-1.") || b.starts_with(b"%PDF-2.")) &&
    b.trim_ascii_end().ends_with(b"%%EOF")
}

pub(crate) fn aad(org:&str,partner:&str,id:&str)->String {
    format!("partner-original:v1:{org}:{partner}:{id}")
}

fn rows(v:&Value)->Option<Vec<Value>> {
    let mut items:Vec<Value>=serde_json::from_str(v.as_str()?).ok()?;
    for item in &mut items {
        let flag=item.get("archived")?.as_i64()?;
        if !matches!(flag,0|1){return None;}
        item["archived"]=json!(flag==1);
    }
    Some(items)
}

async fn directory(db:&D1Database,keys:&[&str])->Result<Response> {
    let result=db.batch(vec![
        query(db,SNAPSHOT,keys)?,
        query(db,include_str!("suppliers/confirmations.sql"),keys)?
    ]).await?;
    let Some(snapshot)=result[0].results::<Value>()?.into_iter().next() else {
        return fail(403,"ACCESS_DENIED");
    };
    let (Some(partners),Some(mut contracts))=(rows(&snapshot["partners"]),rows(&snapshot["contracts"])) else {
        return fail(503,"PARTNER_DIRECTORY_UNAVAILABLE");
    };
    let shared=result[1].results::<Value>()?;
    for contract in &mut contracts {
        let matching=|row:&&Value| row["id"]==contract["id"];
        let sent=shared.iter().filter(matching).count()>0;
        let signed=shared.iter().filter(matching).find(|row|row["revision"]==contract["revision"] && row["confirmed"]==1);
        contract["importShared"]=json!(sent);
        if let Some(row)=signed {
            contract["agreementID"]=row["agreement"].clone();
            contract["confirmedVersion"]=row["version"].clone();
        }
    }
    output(json!({"ok":true,"partners":partners,"contracts":contracts}))
}

async fn original(db:&D1Database,env:&Env,keys:&[&str;3],partner:&str,id:&str)->Result<Response> {
    let [h,d,org]=*keys;
    let Some(row)=query(db,PDF,&[h,d,org,partner,id])?.first::<Value>(None).await? else {
        return fail(404,"PARTNER_DOCUMENT_NOT_FOUND");
    };
    let Some(bytes)=crypto::open_pdf(env,&aad(org,partner,id),row["document"].as_str().unwrap_or("")).await else {
        return fail(503,"PARTNER_DOCUMENT_UNAVAILABLE");
    };
    if !pdf_envelope(&bytes) { return fail(503,"PARTNER_DOCUMENT_UNAVAILABLE"); }
    // Do not return bytes after a revocation while the Worker was decrypting.
    if query(db,ACCESS,keys)?.first::<Value>(None).await?.is_none(){return fail(403,"ACCESS_DENIED");}
    output(json!({"ok":true,"partner":partner,"id":id,"pdf":encode(&bytes)}))
}

pub(crate) async fn dispatch(
    db:&D1Database,env:&Env,h:&str,d:&str,org:&str,parts:&[&str],mut req:Request
)->Result<Response>{
    let keys=[h,d,org];
    let method=req.method().to_string();
    if method=="GET" && parts.is_empty(){return directory(db,&keys).await;}
    if query(db,ACCESS,&keys)?.first::<Value>(None).await?.is_none(){return fail(403,"ACCESS_DENIED");}
    let (partner,contract)=match (method.as_str(),parts) {
        ("GET",[partner,"contracts",id,"pdf"]) if uuid(partner)&&uuid(id)=>{
            return original(db,env,&keys,partner,id).await;
        }
        ("PUT",[partner]) if uuid(partner)=>(*partner,None),
        ("PUT",[partner,"contracts",id]) if uuid(partner)&&uuid(id)=>(*partner,Some(*id)),
        _=>return fail(404,"NOT_FOUND"),
    };
    let limit=if contract.is_some(){MAX_BODY}else{4096};
    if req.headers().get("content-length")?.and_then(|v|v.parse::<usize>().ok()).is_some_and(|v|v>limit) {
        return fail(413,"TOO_LARGE");
    }
    let bytes=req.bytes().await?;
    if bytes.len()>limit {return fail(413,"TOO_LARGE");}
    let Ok(Value::Object(mut fields))=serde_json::from_slice::<Value>(&bytes) else {
        return fail(400,"INVALID_JSON");
    };
    let result=if let Some(id)=contract {
        let pdf=fields.remove("pdf");
        let command=Value::Object(fields);
        let Ok(terms)=Terms::deserialize(&command) else {return fail(422,"INVALID_PARTNER_CONTRACT");};
        if !terms.valid(){return fail(422,"INVALID_PARTNER_CONTRACT");}
        let json=command.to_string();
        if terms.revision==0 {
            let Some(Value::String(encoded))=pdf else {return fail(422,"PARTNER_PDF_REQUIRED");};
            let Some(raw)=decode(&encoded,MAX_PDF).filter(|b|pdf_envelope(b)) else {
                return fail(422,"INVALID_PARTNER_PDF");
            };
            let Some(document)=crypto::seal_pdf(env,&aad(org,partner,id),&raw).await else {
                return fail(503,"PARTNER_DOCUMENT_UNAVAILABLE");
            };
            // Encrypt first, then atomically bind to the current organization,
            // membership, parent version and unused contract identifier.
            query(db,IMPORT,&[h,d,org,&json,partner,id,&document])?.first::<Value>(None).await?
        } else {
            if pdf.is_some(){return fail(422,"PARTNER_ORIGINAL_IMMUTABLE");}
            query(db,TERMS,&[h,d,org,&json,partner,id])?.first::<Value>(None).await?
        }
    } else {
        let command=Value::Object(fields);
        if !Partner::deserialize(&command).is_ok_and(|partner|partner.valid()) {
            return fail(422,"INVALID_PARTNER");
        }
        query(db,PARTNER,&[h,d,org,&command.to_string(),partner])?.first::<Value>(None).await?
    };
    let Some(receipt)=result else {return fail(409,"PARTNER_REVISION_CONFLICT");};
    output(json!({"ok":true,"id":receipt["id"],"revision":receipt["revision"]}))
}
