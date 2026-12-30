//! Journey operations. The sales ledger is read-only here. A guide session
//! cannot use staff endpoints to expand the set of groups, documents or contacts.
use crate::{
    active_sale_crypto as vault,
    active_sale_http::{aad, output, t, valid_phone},
    active_sale_pdf as pdf,
    business_http::{fail, query},
};
use serde_json::{json, Value};
use worker::{D1Database, D1PreparedStatement, Env, Request, Response, Result};

mod writes;

const SCOPE: &str = include_str!("journey_ops/scope.sql");
const GUARD: &str = include_str!("journey_ops/guard.sql");
const PEOPLE: &str = include_str!("journey_ops/people.sql");
const GROUPS: &str = include_str!("journey_ops/groups.sql");
const TARGET: &str = include_str!("journey_ops/target.sql");
const PUBLIC: &str = include_str!("journey_ops/public.sql");
const DOCUMENT: &str = include_str!("journey_ops/document.sql");
const LODGING: [&str; 4] = ["makkahHotel", "makkahRoom", "madinahHotel", "madinahRoom"];
const SCHEDULE: [&str; 5] = ["bus", "meeting", "program", "guideName", "guidePhone"];

fn uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}
fn supported(kind: &str) -> bool {
    matches!(kind, "ticket" | "voucher" | "visa")
}
fn unavailable() -> Result<Response> {
    fail(503, "DOCUMENT_VAULT_UNAVAILABLE")
}
fn conflict() -> Result<Response> {
    fail(409, "JOURNEY_CHANGED")
}
fn forbidden() -> Result<Response> {
    fail(403, "JOURNEY_FORBIDDEN")
}
fn missing() -> Result<Response> {
    fail(404, "JOURNEY_NOT_FOUND")
}
fn invalid() -> Result<Response> {
    fail(422, "INVALID_JOURNEY")
}

async fn decrypted(env: &Env, key: &str, blob: &str) -> Option<Value> {
    let data = vault::open(env, key, blob).await?;
    serde_json::from_str(&data).ok()
}
async fn identity(env: &Env, row: &Value) -> Option<(String, bool)> {
    let slot = row["slot"].as_i64()?;
    let fields = decrypted(env, &aad(row, &format!("traveler:{slot}")), t(row, "data")).await?;
    let name = format!(
        "{} {}",
        fields["firstName"].as_str()?.trim(),
        fields["lastName"].as_str()?.trim()
    );
    Some((name, row["verified"] == 1 && fields["verified"] == true))
}
fn group_key(org: &str, dep: &str, group: &str) -> String {
    format!("journey:v1:{org}:{dep}:group:{group}")
}
fn person_key(org: &str, dep: &str, sale: &str, slot: &str, field: &str) -> String {
    format!("journey:v1:{org}:{dep}:{sale}:{slot}:{field}")
}
fn strings(source: &Value, dest: &mut Value, keys: &[&str]) {
    for &key in keys {
        dest[key] = json!(t(source, key));
    }
}
async fn schedule(env: &Env, org: &str, dep: &str, row: &Value, dest: &mut Value) -> Option<()> {
    let mut value = match row["details"].as_str() {
        Some(blob) => decrypted(env, &group_key(org, dep, t(row, "group_id")), blob).await?,
        None => Value::Null,
    };
    if !value.is_null() && (row["binding"].is_null() || row["binding"] != row["guide_binding"]) {
        value["guideName"] = Value::Null;
        value["guidePhone"] = Value::Null;
    }
    strings(&value, dest, &SCHEDULE);
    dest["meetingAt"] = value["meetingAt"].clone();
    Some(())
}
async fn lodging(env: &Env, key: &str, row: &Value, dest: &mut Value) -> Option<()> {
    let value = match row["lodging"].as_str() {
        Some(blob) => decrypted(env, key, blob).await?,
        None => Value::Null,
    };
    strings(&value, dest, &LODGING);
    dest["documents"] = serde_json::from_str(t(row, "documents")).ok()?;
    Some(())
}

// The caller must authenticate and authorize *this exact traveler* before
// calling either function. Never include these answers in anonymous status.
pub(crate) async fn public_info(
    db: &D1Database,
    env: &Env,
    org: &str,
    sale: &str,
    slot: i64,
) -> Result<Option<Value>> {
    let slot = slot.to_string();
    let args = [org, sale, &slot];
    let Some(row) = query(db, PUBLIC, &args)?.first::<Value>(None).await? else {
        return Ok(None);
    };
    let dep = t(&row, "departure");
    let mut result = json!({"group":t(&row,"name")});
    let key = person_key(org, dep, sale, &slot, "lodging");
    if schedule(env, org, dep, &row, &mut result).await.is_none()
        || lodging(env, &key, &row, &mut result).await.is_none()
    {
        return Ok(None);
    }
    // A contact can be withdrawn or a guide replaced during decryption.
    Ok((query(db, PUBLIC, &args)?
        .first::<Value>(None)
        .await?
        .as_ref()
        == Some(&row))
    .then_some(result))
}
pub(crate) async fn public_document(
    db: &D1Database,
    env: &Env,
    org: &str,
    sale: &str,
    slot: i64,
    kind: &str,
    version: i64,
) -> Result<Option<Value>> {
    if !supported(kind) || version <= 0 {
        return Ok(None);
    }
    let slot = slot.to_string();
    let index = version.to_string();
    let args = [org, sale, &slot, kind, &index];
    let Some(row) = query(db, DOCUMENT, &args)?.first::<Value>(None).await? else {
        return Ok(None);
    };
    let key = person_key(
        org,
        t(&row, "departure"),
        sale,
        &slot,
        &format!("document:{kind}:{version}"),
    );
    let Some(data) = vault::open_pdf(env, &key, t(&row, "cipher")).await else {
        return Ok(None);
    };
    let check = format!("SELECT 1 AS present FROM ({DOCUMENT})");
    if query(db, &check, &args)?
        .first::<Value>(None)
        .await?
        .is_none()
    {
        return Ok(None);
    }
    Ok(Some(
        json!({"pdf":pdf::encode(&data),"version":version,"pages":row["pages"]}),
    ))
}

struct Trip<'a> {
    db: &'a D1Database,
    env: &'a Env,
    args: [&'a str; 7],
    mode: &'a str,
    phase: &'a str,
    revision: i64,
}
impl Trip<'_> {
    fn org(&self) -> &str {
        self.args[2]
    }
    fn dep(&self) -> &str {
        self.args[3]
    }
    // Scope membership, witness and the departure's revision are part of
    // every statement, including the final writes after asynchronous crypto.
    fn scoped(&self, sql: &str, extra: &[&str]) -> Result<D1PreparedStatement> {
        let mut args = self.args.to_vec();
        args.extend_from_slice(extra);
        query(
            self.db,
            &format!("WITH a AS (SELECT * FROM ({SCOPE}) {GUARD} {sql}"),
            &args,
        )
    }
    async fn current(&self) -> Result<bool> {
        let row = query(self.db, SCOPE, &self.args[..5])?
            .first::<Value>(None)
            .await?;
        Ok(row.is_some_and(|r| {
            r["revision"] == self.revision && r["token"] == self.args[5] && r["mode"] == self.mode
        }))
    }
    async fn target(&self, sale: &str, slot: &str) -> Result<Option<Value>> {
        self.scoped(TARGET, &[sale, slot])?
            .first::<Value>(None)
            .await
    }
    async fn person(&self, row: &Value) -> Option<Value> {
        let (name, verified) = identity(self.env, row).await?;
        let phone = if let Some(blob) = row["contact"].as_str() {
            let contact = decrypted(self.env, &aad(row, "contact"), blob).await?;
            contact["phone"].clone()
        } else {
            Value::Null
        };
        let sale = t(row, "id");
        let slot = row["slot"].as_i64()?.to_string();
        let key = |field| person_key(self.org(), self.dep(), sale, &slot, field);
        let issue = match row["issue"].as_str() {
            Some(blob) => vault::open(self.env, &key("issue"), blob).await?,
            None => String::new(),
        };
        let mut result = json!({"saleID":sale,"slot":row["slot"],"name":name,
          "verified":verified,"groupID":row["group_id"],"phone":phone,"sharePhone":row["share"]==1,
          "attendance":row["attendance"],"issue":issue});
        lodging(self.env, &key("lodging"), row, &mut result).await?;
        if let Some(options) = row["allowed"].as_str() {
            result["allowedDocuments"] = serde_json::from_str(options).ok()?;
        }
        Some(result)
    }
    async fn page(&self, page: i64) -> Result<Response> {
        let records = self.scoped(GROUPS, &[])?.all().await?.results::<Value>()?;
        let mut groups = Vec::new();
        for row in records {
            let mut item = json!({"id":row["group_id"],"name":row["name"],"seats":row["seats"],
              "assigned":row["assigned"],"guideAssigned":!row["binding"].is_null()});
            if schedule(self.env, self.org(), self.dep(), &row, &mut item)
                .await
                .is_none()
            {
                return unavailable();
            }
            groups.push(item);
        }
        let records = self
            .scoped(PEOPLE, &[&(page * 40).to_string()])?
            .all()
            .await?
            .results::<Value>()?;
        let more = records.len() > 40;
        let mut items = Vec::new();
        for row in records.iter().take(40) {
            let Some(item) = self.person(row).await else {
                return unavailable();
            };
            items.push(item);
        }
        if !self.current().await? {
            return conflict();
        }
        output(
            json!({"ok":true,"revision":self.revision,"departureID":self.dep(),"phase":self.phase,
           "role":self.mode,"canManage":self.mode=="manager","page":page,"more":more,
           "groups":groups,"items":items}),
        )
    }
    async fn download(
        &self,
        sale: &str,
        slot: &str,
        kind: &str,
        version: &str,
    ) -> Result<Response> {
        if self.mode == "guide" {
            return forbidden();
        }
        let Some(index) = slot.parse::<i64>().ok().filter(|v| (1..=20).contains(v)) else {
            return missing();
        };
        let Ok(version) = version.parse::<i64>() else {
            return missing();
        };
        let sale = sale.to_ascii_lowercase();
        if !uuid(&sale) || self.target(&sale, slot).await?.is_none() {
            return missing();
        }
        let Some(mut result) =
            public_document(self.db, self.env, self.org(), &sale, index, kind, version).await?
        else {
            return missing();
        };
        if !self.current().await? {
            return conflict();
        }
        result["ok"] = json!(true);
        output(result)
    }
}

pub async fn dispatch(
    db: &D1Database,
    env: &Env,
    h: &str,
    d: &str,
    org: &str,
    parts: &[&str],
    mut req: Request,
) -> Result<Response> {
    let Some((departure, rest)) = parts.split_first() else {
        return missing();
    };
    if !uuid(departure) {
        return missing();
    }
    let dep = departure.to_ascii_uppercase();
    let (view, rest) = if let Some(tail) = rest.strip_prefix(&["guide"]) {
        ("guide", tail)
    } else {
        ("staff", rest)
    };
    let Some(scope) = query(db, SCOPE, &[h, d, org, &dep, view])?
        .first::<Value>(None)
        .await?
    else {
        return forbidden();
    };
    let Some(revision) = scope["revision"].as_i64() else {
        return fail(409, "JOURNEY_PLAN_REQUIRED");
    };
    let clock = revision.to_string();
    let trip = Trip {
        db,
        env,
        args: [h, d, org, &dep, view, t(&scope, "token"), &clock],
        mode: t(&scope, "mode"),
        phase: t(&scope, "phase"),
        revision,
    };
    match req.method().to_string().as_str() {
        "GET" => match rest {
            ["clock"] => output(json!({"ok":true,"revision":revision,"phase":trip.phase})),
            ["page", raw, tail @ ..] if tail.len() <= 1 => {
                let Some(page) = raw.parse::<i64>().ok().filter(|v| (0..=25).contains(v)) else {
                    return invalid();
                };
                if (page > 0 || !tail.is_empty()) && tail.first() != Some(&clock.as_str()) {
                    return conflict();
                }
                trip.page(page).await
            }
            ["document", sale, slot, kind, version] => {
                trip.download(sale, slot, kind, version).await
            }
            _ => missing(),
        },
        "PUT" => {
            let limit = if matches!(rest, ["document", _, _, _]) {
                2_000_000
            } else {
                16_384
            };
            if req
                .headers()
                .get("content-length")?
                .and_then(|v| v.parse::<usize>().ok())
                .is_some_and(|n| n > limit)
            {
                return fail(413, "TOO_LARGE");
            }
            let bytes = req.bytes().await?;
            if bytes.len() > limit {
                return fail(413, "TOO_LARGE");
            }
            let Ok(body) = serde_json::from_slice::<Value>(&bytes) else {
                return fail(400, "INVALID_JSON");
            };
            if body["expectedRevision"].as_i64() != Some(revision) {
                return conflict();
            }
            trip.write(rest, &body).await
        }
        _ => missing(),
    }
}
