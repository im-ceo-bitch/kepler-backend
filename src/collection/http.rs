use super::*;
use crate::{
    active_sale_crypto as crypto,
    active_sale_http::output,
    business_http::{fail, query},
};
use futures_util::StreamExt;
use kepler_identity::{random_token, sha256_hex};
use worker::{D1Database, Env, Method, Request, Response, Result};
const READ: &str = include_str!("read.sql");
const PRIOR: &str = include_str!("prior.sql");
const COMMIT: &str = include_str!("commit.sql");
const LANDING: &str = "https://iumrah-backend.helloiumrah.workers.dev/api/business/v1/pay";
const STARTED:&str="SELECT s.at,d.outcome FROM kb_collection_start s LEFT JOIN kb_collection_dispatch d ON s.session=d.session WHERE s.link=?1 AND s.session=?2";

async fn body(mut req: Request) -> Option<Value> {
    if !req
        .headers()
        .get("content-type")
        .ok()??
        .split(';')
        .next()?
        .trim()
        .eq_ignore_ascii_case("application/json")
    {
        return None;
    }
    let mut buf = Vec::new();
    let mut stream = Box::pin(req.stream().ok()?);
    while let Some(chunk) = stream.next().await {
        let part = chunk.ok()?;
        if part.len() > 2048usize.saturating_sub(buf.len()) {
            return None;
        }
        buf.extend(part);
    }
    serde_json::from_slice(&buf).ok()
}
fn parse(mut row: Value) -> Result<Value> {
    for field in ["data", "receipts"] {
        if let Some(s) = row[field].as_str() {
            row[field] = serde_json::from_str(s)?;
        }
    }
    Ok(row)
}
async fn enrolled(db: &D1Database, env: &Env, r: &Value) -> Result<bool> {
    let Ok(c) = kepler::config(env, r) else {
        return Ok(false);
    };
    let sql =
        "SELECT 1 AS enabled FROM kb_collection_sandbox WHERE org=?1 AND tenant=?2 AND enabled=1";
    Ok(query(db, sql, &[t(r, "org"), t(&c, "tenant")])?
        .first::<Value>(None)
        .await?
        .is_some())
}
async fn started(db: &D1Database, r: &mut Value) -> Result<bool> {
    let d = &mut r["data"];
    if d["session"].is_null() {
        return Ok(false);
    }
    let res = query(db, STARTED, &[t(d, "id"), t(d, "session")])?
        .first::<Value>(None)
        .await?;
    if let Some(entry) = res {
        if let Some(v) = entry["outcome"].as_str() {
            let result: Value = serde_json::from_str(v)?;
            for k in ["authorizationOperationID", "decisionID"] {
                if d[k].is_null() && !result[k].is_null() {
                    d[k] = result[k].clone();
                }
            }
        }
        return Ok(true);
    }
    Ok(false)
}
fn aad(r: &Value, d: &Value) -> String {
    format!(
        "pay08/{}/{}/{}/{}",
        t(r, "org"),
        t(r, "id"),
        t(d, "id"),
        t(d, "session")
    )
}
async fn snapshot(db: &D1Database, env: &Env, mut row: Value) -> Result<Response> {
    let on = enrolled(db, env, &row).await?;
    let sent = started(db, &mut row).await?;
    let d = &row["data"];
    let mut link = None;
    if on
        && !sent
        && d["status"] == "open"
        && n(d, "expiresAt") > n(&row, "now")
        && row["canRefresh"] == 1
    {
        let Some(secret) = crypto::open(env, &aad(&row, d), t(d, "sealedToken")).await else {
            return fail(503, "PAYMENT_LINK_UNAVAILABLE");
        };
        if sha256_hex(&secret) != d["tokenHash"] {
            return fail(503, "PAYMENT_LINK_UNAVAILABLE");
        }
        link = Some(format!("{LANDING}#{}.{}", t(d, "id"), secret));
    }
    output(view(&row, on, sent, link))
}
struct Scope<'a> {
    db: &'a D1Database,
    env: &'a Env,
    keys: [&'a str; 4],
}
impl Scope<'_> {
    async fn read(&self) -> Result<Option<Value>> {
        query(self.db, READ, &self.keys)?
            .first::<Value>(None)
            .await?
            .map(parse)
            .transpose()
    }
    async fn commit(&self, r: &Value, d: &mut Value, cmd: &str, fp: &str) -> Result<bool> {
        let [h, dev, org, sale] = self.keys;
        d["revision"] = json!(n(&r["data"], "revision").max(0) + 1);
        d["updated"] = r["now"].clone();
        let rev = n(r, "revision").to_string();
        let payload = d.to_string();
        let written = query(
            self.db,
            COMMIT,
            &[h, dev, org, sale, &payload, cmd, fp, &rev],
        )?
        .first::<Value>(None)
        .await?;
        if written.is_some() {
            return Ok(true);
        }
        Ok(self.replay(r, cmd, fp).await? == Some(true))
    }
    async fn replay(&self, r: &Value, cmd: &str, fp: &str) -> Result<Option<bool>> {
        let [h, dev, org, sale] = self.keys;
        let p = query(self.db, PRIOR, &[h, dev, org, sale, cmd])?
            .first::<Value>(None)
            .await?;
        Ok(p.map(|x| x["uid"] == r["uid"] && x["fingerprint"] == fp))
    }
    async fn latest(&self) -> Result<Response> {
        match self.read().await? {
            Some(row) => snapshot(self.db, self.env, row).await,
            None => fail(403, "ACCESS_DENIED"),
        }
    }
}

async fn prepare(env: &Env, row: &Value, d: &mut Value) -> bool {
    let Ok(fields) = kepler::prepare(env, row).await else {
        return false;
    };
    let Some(secret) = random_token() else {
        return false;
    };
    let mut next = d.clone();
    merge(&mut next, fields);
    let Some(sealed) = crypto::seal(env, &aad(row, &next), &secret).await else {
        return false;
    };
    next["sealedToken"] = json!(sealed);
    next["tokenHash"] = json!(sha256_hex(&secret));
    next["issue"] = Value::Null;
    *d = next;
    true
}

async fn reconcile(env: &Env, row: &Value, d: &mut Value, id: &str) -> bool {
    let Ok(config) = kepler::config(env, row) else {
        return false;
    };
    let role = "financial_auditor";
    if kepler::context(&config, role).await.is_err() {
        return false;
    }
    let path = format!("/v1/treasury/statements/{id}");
    let Ok(report) = kepler::call(&config, role, &path, None, None).await else {
        return false;
    };
    statement::apply(d, &report, id, t(&config, "evidence_source"))
}

// Re-read provider and Travel evidence before every posting, even when
// the phone still displays a previous capture or a since-reversed debit.
async fn inspect(env: &Env, r: &Value, d: &mut Value, sent: bool, statement_id: Option<String>) {
    let Ok(fields) = kepler::refresh(env, r).await else {
        d["issue"] = json!("CHECK_REQUIRED");
        if d["status"] == "open" && sent {
            d["status"] = json!("review")
        }
        return;
    };
    if n(&fields, "lifecycleRevision") < n(d, "lifecycleRevision") {
        d["issue"] = json!("CHECK_REQUIRED");
        return;
    }
    let old = d["status"].clone();
    merge(d, fields);
    d["issue"] = Value::Null;
    if sent && d["status"] == "open" {
        d["status"] = json!("review");
    }
    if d["status"] == "review" {
        d["issue"] = json!("CHECK_REQUIRED")
    }
    if let Some(m) = statement::movement(d) {
        d["status"] = if d["onlineMinor"] == 0 {
            json!("captured")
        } else if m.state == "refunded" {
            json!("refundPending")
        } else {
            json!("dispute")
        };
        d["issue"] = json!("WAITING_FOR_BANK");
        if let Some(id) = statement_id {
            if !reconcile(env, r, d, &id).await {
                d["issue"] = json!("STATEMENT_MISMATCH")
            }
        }
    } else if d["onlineMinor"] != 0
        && d["returnedMinor"]
            .as_i64()
            .is_some_and(|v| n(d, "onlineMinor") - n(d, "refundedMinor") != n(d, "amountMinor") - v)
    {
        d["status"] = json!("review");
        d["issue"] = json!("CHECK_REQUIRED")
    } else if d["status"] == "dispute"
        && n(d, "refundedMinor") > 0
        && d["returns"].as_array().is_some_and(|a| {
            a.iter().all(|v| {
                matches!(
                    t(v, "status"),
                    "lost" | "won" | "recovered" | "succeeded" | "canceled" | "failed"
                )
            })
        })
    {
        d["status"] = json!("reversed");
    } else if d["status"] == "captured" && d["onlineMinor"] != 0 {
        d["status"] = old;
    }
}
pub async fn dispatch(
    db: &D1Database,
    env: &Env,
    keys: [&str; 4],
    req: Request,
) -> Result<Response> {
    let s = Scope { db, env, keys };
    if req.url()?.query().is_some() || !uuid(&keys[3].to_ascii_lowercase()) {
        return fail(404, "NOT_FOUND");
    }
    if req.method() == Method::Get {
        return s.latest().await;
    }
    if req.method() != Method::Post {
        return fail(405, "METHOD_NOT_ALLOWED");
    }
    let Some(mut q) = body(req).await.filter(valid_request) else {
        return fail(422, "INVALID_PAYMENT_COMMAND");
    };
    let Some(mut r) = s.read().await? else {
        return fail(403, "ACCESS_DENIED");
    };
    let cmd = t(&q, "id").to_ascii_lowercase();
    q.sort_all_objects();
    let fp = sha256_hex(&q.to_string());
    if let Some(same) = s.replay(&r, &cmd, &fp).await? {
        if !same {
            return fail(409, "PAYMENT_KEY_REUSED");
        }
        return s.latest().await;
    }
    let op = t(&q, "action");
    let sent = started(db, &mut r).await?;
    if n(&r["data"], "revision").max(0) != n(&q, "revision") {
        return fail(409, "PAYMENT_CHANGED");
    }
    if !enrolled(db, env, &r).await? {
        return fail(503, "PAYMENT_SANDBOX_NOT_CONFIGURED");
    }
    if !actions(&r, true, sent).contains(&op) {
        return fail(409, "PAYMENT_ACTION_UNAVAILABLE");
    }
    let mut d = r["data"].clone();
    let mut command = cmd.clone();
    let mut fingerprint = fp.clone();
    if op == "create" {
        let amount = n(&r, "total") - n(&r, "paid");
        if q["amountMinor"] != amount {
            return fail(409, "PAYMENT_BALANCE_CHANGED");
        }
        let fields = match kepler::pin(env, &r) {
            Ok(v) => v,
            Err(e) => return fail(409, e),
        };
        d = json!({"id":cmd,"status":"preparing","amountMinor":amount,"onlineMinor":0,"refundedMinor":0,
     "capturedMinor":0,"disputedMinor":0,"returns":[],"postings":[]});
        merge(&mut d, fields);
        // Durable pin before contacting Kepler. A lost result can be recovered
        // from exactly the same contract, receipts and idempotency keys.
        if !s.commit(&r, &mut d, &cmd, &fp).await? {
            return fail(409, "PAYMENT_CHANGED");
        }
        let Some(fresh) = s.read().await? else {
            return fail(403, "ACCESS_DENIED");
        };
        if fresh["data"]["id"] != cmd || fresh["data"]["revision"] != 1 || fresh["canRefresh"] != 1
        {
            return s.latest().await;
        }
        r = fresh;
        d = r["data"].clone();
        let Some(id) = crypto::uuid() else {
            return fail(503, "PAYMENT_CHECK_REQUIRED");
        };
        command = id;
        fingerprint = sha256_hex(&format!("complete:{cmd}"));
    }
    if d["status"] == "preparing" || op == "renew" {
        if !prepare(env, &r, &mut d).await {
            d["issue"] = json!("PREPARE_UNKNOWN")
        }
    } else if op == "capture" {
        match kepler::advance(env, &r).await {
            Ok(fields) => {
                merge(&mut d, fields);
                d["captureAttempt"] = json!(true);
                d["issue"] = Value::Null
            }
            Err(_) => {
                d["issue"] = json!("CHECK_REQUIRED");
                d["status"] = json!("review");
                d["lifecycleStatus"] = json!("unknown")
            }
        }
    } else {
        let id = (op == "reconcile").then(|| t(&q, "statementID").to_ascii_lowercase());
        inspect(env, &r, &mut d, sent, id).await;
    }
    if !s.commit(&r, &mut d, &command, &fingerprint).await? {
        return fail(409, "PAYMENT_CHANGED");
    }
    s.latest().await
}
const START: &str = "INSERT INTO kb_collection_start(link,session,at)
 SELECT c.id,json_extract(c.data,'$.session'),unixepoch() FROM kb_collection_current c
 JOIN kb_collection_sale s ON s.org=c.org AND s.id=c.sale
 JOIN kb_org o ON o.id=c.org AND o.legal<>'suspended'
 JOIN kb_collection_sandbox k ON k.org=c.org AND k.enabled=1 AND k.tenant=c.tenant
 WHERE c.id=?1 AND c.status='open' AND json_extract(c.data,'$.session')=?2
 AND json_extract(c.data,'$.tokenHash')=?3 AND json_extract(c.data,'$.expiresAt')>unixepoch()
 AND s.phase<>'closed' AND s.paid+c.amount=s.total AND s.legacy=0
 ON CONFLICT DO NOTHING RETURNING at";
fn public_view(r: &Value, sent: bool) -> Result<Response> {
    let d = &r["data"];
    let state = if d["status"] == "open" && sent {
        "review"
    } else {
        t(d, "status")
    };
    output(
        json!({"ok":true,"sandbox":true,"amountMinor":d["amountMinor"],"currency":"USD","status":state,
    "allowStart":state=="open" && n(d,"expiresAt")>n(r,"now")}),
    )
}
fn page() -> Result<Response> {
    let Some(nonce) = random_token() else {
        return fail(503, "UNAVAILABLE");
    };
    let mut r = Response::from_html(include_str!("pay.html").replace("%%NONCE%%", &nonce))?;
    let h = r.headers_mut();
    h.set("content-security-policy",&format!("default-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'; connect-src 'self'; style-src 'nonce-{nonce}'; script-src 'nonce-{nonce}'"))?;
    h.set("referrer-policy", "no-referrer")?;
    h.set("cache-control", "private, no-store")?;
    h.set("cross-origin-resource-policy", "same-origin")?;
    h.set("x-frame-options", "DENY")?;
    Ok(r)
}
pub async fn public(env: &Env, req: Request) -> Result<Response> {
    if req.url()?.query().is_some() {
        return fail(404, "NOT_FOUND");
    }
    if req.method() == Method::Get {
        return page();
    }
    if req.method() != Method::Post {
        return fail(405, "METHOD_NOT_ALLOWED");
    }
    if !crate::native_business_release::origin_allowed(&req)? {
        return fail(403, "ACCESS_DENIED");
    }
    let Some(q) = body(req).await else {
        return fail(400, "INVALID_REQUEST");
    };
    let (id, key) = (t(&q, "id"), t(&q, "token"));
    let op = t(&q, "action");
    if !uuid(id)
        || key.len() != 43
        || !key
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        || !matches!(op, "check" | "start")
        || q.as_object().map(|v| v.len()) != Some(3)
    {
        return fail(404, "NOT_FOUND");
    }
    let hash = sha256_hex(key);
    let db = env.d1("HOTELS_DB")?;
    let Some(row) = query(&db, include_str!("public.sql"), &[id, &hash])?
        .first::<Value>(None)
        .await?
    else {
        return fail(404, "NOT_FOUND");
    };
    let mut r = parse(row)?;
    if !enrolled(&db, env, &r).await?
        || r["phase"] == "closed"
        || n(&r["data"], "expiresAt") <= n(&r, "now")
    {
        return fail(410, "PAYMENT_SESSION_EXPIRED");
    }
    let sent = started(&db, &mut r).await?;
    if op == "check" || sent || r["data"]["status"] != "open" {
        return public_view(&r, sent);
    }
    let session = t(&r["data"], "session");
    if query(&db, START, &[id, session, &hash])?
        .first::<Value>(None)
        .await?
        .is_none()
    {
        return fail(409, "PAYMENT_CHANGED");
    }
    // Public consent may only queue authorization. Never capture or settle here.
    if let Ok(outcome) = kepler::start(env, &r).await {
        let sql="INSERT INTO kb_collection_dispatch(session,outcome) VALUES(?1,?2) ON CONFLICT DO NOTHING";
        query(&db, sql, &[session, &outcome.to_string()])?
            .run()
            .await?;
    }
    public_view(&r, true)
}
