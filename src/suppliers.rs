//! Bilateral supplier desk. A revision orders commands, a version identifies
//! business terms, and activeVersion is the last countersigned set of terms.
//! These three numbers are deliberately independent.
use crate::{
    active_sale_crypto as crypto,
    active_sale_http::{output, t},
    active_sale_payment_projection::uuid,
    agency_partners::{aad, pdf_envelope},
    business_http::{fail, query},
    supplier_proof,
};
use futures_util::StreamExt;
use kepler_identity::{sha256_bytes_hex, sha256_hex};
use serde_json::{json, Value};
use worker::{D1Database, Env, Request, Response, Result};

const ACCESS: &str = "SELECT * FROM kb_supplier_actor WHERE hash=?1 AND device=?2 AND org=?3";
const PAGE:&str="SELECT h.* FROM kb_supplier_actor a JOIN kb_supplier_head h ON a.org IN(h.agency,h.supplier)
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 ORDER BY h.seq DESC LIMIT 101 OFFSET CAST(?4 AS INTEGER)";
const SCOPE: &str = include_str!("suppliers/scope.sql");
const EVENTS: &str = include_str!("suppliers/events.sql");
const INVITE: &str = include_str!("suppliers/invite.sql");
const POST: &str = include_str!("suppliers/post.sql");
const IMPORT: &str = include_str!("suppliers/import.sql");
const ORIGINAL: &str = include_str!("suppliers/original.sql");
const MAX_BYTES: usize = 16 * 1024;

fn number(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or(-1)
}
fn exact(v: &Value, keys: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|m| m.len() == keys.len() && keys.iter().all(|k| m.contains_key(*k)))
}
fn label(s: &str, limit: usize, multiline: bool) -> bool {
    s.chars().count() <= limit
        && !s.chars().any(|c| {
            (c.is_control() && !(multiline && c == '\n'))
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{200b}'|'\u{feff}')
        })
}
fn valid_terms(v: &Value) -> bool {
    let n = t(v, "number");
    let quota = number(v, "quota");
    let release = number(v, "releaseDays");
    exact(
        v,
        &[
            "number",
            "kind",
            "unit",
            "currency",
            "startDay",
            "endDay",
            "paymentDays",
            "releaseDays",
            "tariffMinor",
            "quota",
            "conditions",
        ],
    ) && !n.trim().is_empty()
        && n.trim() == n
        && label(n, 80, false)
        && n.len() <= 180
        && v["conditions"]
            .as_str()
            .is_some_and(|s| label(s, 1200, true))
        && matches!(t(v, "unit"), "person" | "room_night" | "group")
        && matches!(t(v, "currency"), "USD" | "UZS" | "EUR" | "SAR")
        && (0..=47846).contains(&number(v, "endDay"))
        && (0..=number(v, "endDay")).contains(&number(v, "startDay"))
        && (0..=3650).contains(&number(v, "paymentDays"))
        && (0..=3650).contains(&release)
        && (1..=1_000_000_000_000).contains(&number(v, "tariffMinor"))
        && match t(v, "kind") {
            "price" => quota == 0 && release == 0,
            "quota" | "guarantee" => (1..=100000).contains(&quota),
            _ => false,
        }
}
fn valid(c: &Value, invite: bool) -> bool {
    if !uuid(t(c, "id")) {
        return false;
    }
    if invite {
        let slug = t(c, "targetSlug");
        let title = t(c, "title");
        return exact(
            c,
            &[
                "action",
                "id",
                "targetSlug",
                "side",
                "component",
                "title",
                "publicKey",
            ],
        ) && t(c, "action") == "invite"
            && matches!(t(c, "side"), "agency" | "supplier")
            && matches!(
                t(c, "component"),
                "flight" | "hotel" | "transfer" | "meal" | "guide" | "visa" | "ziyarat" | "other"
            )
            && !title.trim().is_empty()
            && title == title.trim()
            && label(title, 100, false)
            && (1..=63).contains(&slug.len())
            && slug
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && t(c, "publicKey").len() == 87;
    }
    if !(1..=250).contains(&number(c, "revision")) {
        return false;
    }
    let shape = |fields: &[&str]| {
        c.as_object().is_some_and(|m| {
            m.len() == 3 + fields.len() && fields.iter().all(|k| m.contains_key(*k))
        })
    };
    match t(c, "action") {
        "join" => shape(&["publicKey"]) && t(c, "publicKey").len() == 87,
        "decline" | "withdraw" | "end" | "accept" => shape(&[]),
        "request" | "message" => {
            shape(&["text"]) && !t(c, "text").trim().is_empty() && label(t(c, "text"), 1000, true)
        }
        "offer" => shape(&["terms"]) && valid_terms(&c["terms"]),
        "import" => {
            shape(&["importID", "importRevision", "conditions"])
                && uuid(t(c, "importID"))
                && (1..=u32::MAX as i64).contains(&number(c, "importRevision"))
                && c["conditions"]
                    .as_str()
                    .is_some_and(|s| label(s, 1200, true))
        }
        "sign" => {
            shape(&["signature", "version"])
                && (1..=30).contains(&number(c, "version"))
                && t(c, "signature").len() == 86
        }
        _ => false,
    }
}
fn card(h: &Value) -> Result<Value> {
    let invite: Value = serde_json::from_str(t(h, "invite"))?;
    let party = |side: &str| {
        let v = &invite[side];
        json!({"id":v["id"],"name":v["name"],"slug":v["slug"],"verified":h[format!("{side}Verified")]==1})
    };
    Ok(
        json!({"id":h["agreement"],"agency":party("agency"),"supplier":party("supplier"),"inviter":h["inviter"],
        "component":invite["component"],"title":invite["title"],"revision":h["revision"],"version":h["version"],
        "activeVersion":h["active"],"state":h["state"],"expiry":h["expiry"],"changed":h["changed"]}),
    )
}
struct Snapshot {
    head: Value,
    events: Vec<Value>,
}
impl Snapshot {
    fn owner(&self) -> bool {
        self.head["role"] == "owner"
    }
    fn key(&self) -> &str {
        let h = &self.head;
        t(
            h,
            if h["org"] == h["agency"] {
                "agencyKey"
            } else {
                "supplierKey"
            },
        )
    }
    fn receipt(&self, cmd: &Value, fingerprint: &str) -> Option<bool> {
        self.events.iter().find(|e| e["id"] == cmd["id"]).map(|e| {
            e["actor"] == self.head["uid"]
                && e["org"] == self.head["org"]
                && e["fingerprint"] == fingerprint
        })
    }
    fn project(&self) -> Result<Value> {
        let h = &self.head;
        let invite: Value = serde_json::from_str(t(h, "invite"))?;
        let signer = |side: &str| {
            let mut s = invite[side].clone();
            s["key"] = h[format!("{side}Key")].clone();
            s
        };
        let mut events = Vec::new();
        let mut editions: Vec<Value> = Vec::new();
        for e in &self.events {
            let p: Value = serde_json::from_str(t(e, "payload"))?;
            events.push(json!({"id":e["id"],"actor":e["actor"],"org":e["org"],"action":e["action"],
              "version":e["version"],"revision":e["revision"],"created":e["created"],"text":p["text"]}));
            match t(e,"action"){
                "offer"|"import"=>editions.push(json!({
                    "version":e["version"],"proposer":e["org"],"terms":p["terms"],"accepted":false,
                    "importID":p["importID"],"importRevision":p["importRevision"],"pdfSHA256":p["pdfSHA256"],
                    "agencySigner":signer("agency"),"supplierSigner":signer("supplier")
                })),
                "accept"|"sign"=>{
                    let Some(latest)=editions.last_mut().filter(|x|x["version"]==e["version"]) else{
                        return Err(worker::Error::RustError("SUPPLIER_LOG_INVALID".into()))
                    };
                    if e["action"]=="accept" {
                        latest["accepted"]=json!(true);
                        latest["challenge"]=p["challenge"].clone();
                    } else {
                        latest[if e["org"]==h["agency"]{"agencySignature"}else{"supplierSignature"}]=p["signature"].clone();
                    }
                }
                _=>{}
            }
        }
        let open = h["intact"] == 1
            && matches!(
                t(h, "state"),
                "open" | "requested" | "offered" | "accepted" | "active"
            );
        let sign = open
            && self.owner()
            && h["state"] == "accepted"
            && h["agencyVerified"] == 1
            && h["supplierVerified"] == 1;
        Ok(
            json!({"ok":true,"uid":h["uid"],"org":h["org"],"owner":self.owner(),"card":card(h)?,"events":events,
           "editions":editions,"canSign":sign,"canNegotiate":open,"myKey":(!self.key().is_empty()).then(||self.key())}),
        )
    }
}
// Sign exactly the UTF-8 bytes returned to both parties at acceptance. No
// dates, prices, identities or document hashes are taken from the sign POST.
fn challenge(detail: &Value, edition: &Value, accept: &str) -> String {
    let card = &detail["card"];
    json!({"domain":"iumrah.business.supplier.v1","agreementID":card["id"],"version":edition["version"],
      "component":card["component"],"title":card["title"],"agency":edition["agencySigner"],
      "supplier":edition["supplierSigner"],"terms":edition["terms"],"proposer":edition["proposer"],
      "importID":edition["importID"],"importRevision":edition["importRevision"],"pdfSHA256":edition["pdfSHA256"],"acceptID":accept}).to_string()
}

struct Scope<'a> {
    db: &'a D1Database,
    env: &'a Env,
    h: &'a str,
    d: &'a str,
    org: &'a str,
}
impl Scope<'_> {
    async fn list(&self, n: u32) -> Result<Response> {
        let keys = [self.h, self.d, self.org];
        let results = self
            .db
            .batch(vec![
                query(self.db, ACCESS, &keys)?,
                query(
                    self.db,
                    PAGE,
                    &[self.h, self.d, self.org, &(n * 100).to_string()],
                )?,
            ])
            .await?;
        let Some(a) = results[0].results::<Value>()?.into_iter().next() else {
            return fail(403, "ACCESS_DENIED");
        };
        let all = results[1].results::<Value>()?;
        let items = all.iter().take(100).map(card).collect::<Result<Vec<_>>>()?;
        output(
            json!({"ok":true,"org":self.org,"uid":a["uid"],"owner":a["role"]=="owner","slug":a["slug"],
           "verified":a["verified"]==1,"items":items,"more":all.len()>100}),
        )
    }

    async fn snapshot(&self, id: &str) -> Result<Option<Snapshot>> {
        let keys = [self.h, self.d, self.org, id];
        let results = self
            .db
            .batch(vec![
                query(self.db, SCOPE, &keys)?,
                query(self.db, EVENTS, &keys)?,
            ])
            .await?;
        let Some(head) = results[0].results::<Value>()?.into_iter().next() else {
            return Ok(None);
        };
        Ok(Some(Snapshot {
            head,
            events: results[1].results::<Value>()?,
        }))
    }

    async fn decrypt(&self, row: &Value) -> Option<Vec<u8>> {
        crypto::open_pdf(
            self.env,
            &aad(t(row, "org"), t(row, "partner"), t(row, "id")),
            t(row, "document"),
        )
        .await
        .filter(|b| pdf_envelope(b))
    }
    async fn pdf(&self, id: &str, version: u32) -> Result<Response> {
        let keys = [self.h, self.d, self.org, id];
        let Some(row) = query(
            self.db,
            ORIGINAL,
            &[self.h, self.d, self.org, id, &version.to_string()],
        )?
        .first::<Value>(None)
        .await?
        else {
            return fail(404, "SUPPLIER_DOCUMENT_NOT_FOUND");
        };
        let Some(bytes) = self.decrypt(&row).await else {
            return fail(503, "SUPPLIER_DOCUMENT_UNAVAILABLE");
        };
        let digest = sha256_bytes_hex(&bytes);
        if digest != t(&row, "digest") {
            return fail(503, "SUPPLIER_DOCUMENT_UNAVAILABLE");
        }
        if query(self.db, SCOPE, &keys)?
            .first::<Value>(None)
            .await?
            .is_none()
        {
            return fail(403, "ACCESS_DENIED");
        }
        output(
            json!({"ok":true,"version":version,"pdf":crate::active_sale_pdf::encode(&bytes),"sha256":digest}),
        )
    }
    async fn command(&self, a: &Value, id: &str, c: Value, invite: bool) -> Result<Response> {
        let op = t(&c, "action");
        if a["role"] != "owner" && !matches!(op, "request" | "offer" | "message") {
            return fail(403, "ACCESS_DENIED");
        }
        // Retry after a lost response is safe even if another device has moved
        // the thread forward. Do not acknowledge a different actor or payload.
        let fp = sha256_hex(&json!([self.org, a["uid"], id, c]).to_string());
        let prior = self.snapshot(id).await?;
        if let Some(s) = prior.as_ref() {
            if let Some(same) = s.receipt(&c, &fp) {
                if same {
                    return output(s.project()?);
                }
                return fail(409, "SUPPLIER_CONFLICT");
            }
        }
        if matches!(op, "invite" | "join") && !supplier_proof::valid_key(t(&c, "publicKey")).await {
            return fail(422, "SUPPLIER_KEY_INVALID");
        }
        if invite {
            query(
                self.db,
                INVITE,
                &[self.h, self.d, self.org, &c.to_string(), &fp],
            )?
            .first::<Value>(None)
            .await?;
        } else {
            let Some(s) = prior else {
                return fail(404, "SUPPLIER_NOT_FOUND");
            };
            let h = &s.head;
            if c["revision"] != h["revision"] {
                return fail(409, "SUPPLIER_CONFLICT");
            }
            let mut state = t(h, "state");
            let mut version = number(h, "version");
            let mut active = number(h, "active");
            let payload = match op {
                "withdraw" => {
                    state = "withdrawn";
                    json!({})
                }
                "decline" => {
                    state = "declined";
                    json!({})
                }
                "join" => {
                    state = "open";
                    json!({"publicKey":c["publicKey"]})
                }
                "end" => {
                    state = "ended";
                    json!({})
                }
                "message" | "request" => {
                    if op == "request" {
                        state = "requested";
                    }
                    json!({"text":c["text"]})
                }
                "offer" => {
                    version += 1;
                    state = "offered";
                    json!({"terms":c["terms"]})
                }
                "import" => {
                    let rev = number(&c, "importRevision").to_string();
                    let args = [self.h, self.d, self.org, id, t(&c, "importID"), &rev];
                    let Some(mut row) = query(self.db, IMPORT, &args)?.first::<Value>(None).await?
                    else {
                        return fail(409, "SUPPLIER_CONFLICT");
                    };
                    let Some(bytes) = self.decrypt(&row).await else {
                        return fail(503, "SUPPLIER_DOCUMENT_UNAVAILABLE");
                    };
                    let Some(fields) = row.as_object_mut() else {
                        return fail(503, "SUPPLIER_DOCUMENT_UNAVAILABLE");
                    };
                    for private in ["id", "partner", "org", "document"] {
                        fields.remove(private);
                    }
                    row["conditions"] = c["conditions"].clone();
                    if !valid_terms(&row) {
                        return fail(422, "SUPPLIER_TERMS_INVALID");
                    }
                    version += 1;
                    state = "offered";
                    json!({"terms":row,"importID":c["importID"],"importRevision":c["importRevision"],"pdfSHA256":sha256_bytes_hex(&bytes)})
                }
                "accept" => {
                    if state != "offered" {
                        return fail(409, "SUPPLIER_CONFLICT");
                    }
                    let detail = s.project()?;
                    let edition = &detail["editions"][(version - 1) as usize];
                    let bytes = challenge(&detail, edition, t(&c, "id"));
                    state = "accepted";
                    json!({"challenge":bytes,"digest":sha256_hex(&bytes)})
                }
                "sign" => {
                    if c["version"] != h["version"]
                        || state != "accepted"
                        || h["agencyVerified"] != 1
                        || h["supplierVerified"] != 1
                        || h["intact"] != 1
                    {
                        return fail(409, "SUPPLIER_CONFLICT");
                    }
                    let detail = s.project()?;
                    let edition = &detail["editions"][(version - 1) as usize];
                    let bytes = t(edition, "challenge");
                    if bytes.is_empty()
                        || !supplier_proof::verify(s.key(), bytes, t(&c, "signature")).await
                    {
                        return fail(422, "SUPPLIER_SIGNATURE_INVALID");
                    }
                    let agency = h["agency"] == self.org;
                    if !edition[if agency {
                        "supplierSignature"
                    } else {
                        "agencySignature"
                    }]
                    .is_null()
                    {
                        active = version;
                        state = "active";
                    }
                    json!({"signature":c["signature"],"digest":sha256_hex(bytes)})
                }
                _ => return fail(422, "INVALID_SUPPLIER_ACTION"),
            };
            let commit = json!({"id":c["id"],"action":op,"revision":h["revision"],
              "state":state,"version":version,"active":active,"payload":payload});
            query(
                self.db,
                POST,
                &[self.h, self.d, self.org, id, &commit.to_string(), &fp],
            )?
            .first::<Value>(None)
            .await?;
        }
        // Re-read under current authority; a racing exact retry is success.
        if let Some(s) = self.snapshot(id).await? {
            if s.receipt(&c, &fp) == Some(true) {
                return output(s.project()?);
            }
        }
        fail(409, "SUPPLIER_CONFLICT")
    }
}

pub(crate) async fn dispatch(
    db: &D1Database,
    env: &Env,
    h: &str,
    d: &str,
    org: &str,
    parts: &[&str],
    mut req: Request,
) -> Result<Response> {
    let scope = Scope { db, env, h, d, org };
    if req.method() == worker::Method::Get {
        match parts {
            [] => return scope.list(0).await,
            ["page", n] => {
                if let Ok(page @ 0..=1_000_000) = n.parse::<u32>() {
                    return scope.list(page).await;
                }
            }
            [id] if uuid(id) => {
                let Some(s) = scope.snapshot(id).await? else {
                    return fail(404, "SUPPLIER_NOT_FOUND");
                };
                return output(s.project()?);
            }
            [id, "pdf", v] if uuid(id) => {
                if let Ok(n @ 1..=30) = v.parse::<u32>() {
                    return scope.pdf(id, n).await;
                }
            }
            _ => {}
        }
        return fail(404, "NOT_FOUND");
    }
    if req.method() != worker::Method::Post
        || !(parts.is_empty() || matches!(parts,[id] if uuid(id)))
    {
        return fail(404, "NOT_FOUND");
    }
    let Some(a) = query(db, ACCESS, &[h, d, org])?
        .first::<Value>(None)
        .await?
    else {
        return fail(403, "ACCESS_DENIED");
    };
    let mut body = Vec::new();
    let Ok(mut chunks) = req.stream() else {
        return fail(400, "INVALID_JSON");
    };
    while let Some(chunk) = chunks.next().await {
        let bytes = chunk?;
        if bytes.len() > MAX_BYTES.saturating_sub(body.len()) {
            return fail(413, "TOO_LARGE");
        }
        body.extend_from_slice(&bytes);
    }
    let Ok(mut command) = serde_json::from_slice::<Value>(&body) else {
        return fail(400, "INVALID_JSON");
    };
    if !valid(&command, parts.is_empty()) {
        return fail(422, "INVALID_SUPPLIER_ACTION");
    }
    command.sort_all_objects();
    let id = parts
        .first()
        .copied()
        .unwrap_or_else(|| t(&command, "id"))
        .to_string();
    scope.command(&a, &id, command, parts.is_empty()).await
}
