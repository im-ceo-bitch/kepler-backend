use super::*;
use crate::{
    active_sale_crypto::uuid as next_id,
    active_sale_http::output,
    business_http::{fail, query},
};
use futures_util::StreamExt;
use kepler_identity::sha256_hex;
use worker::{D1Database, Env, Method, Request, Response, Result};

struct Desk<'a> {
    db: &'a D1Database,
    env: &'a Env,
    keys: [&'a str; 3],
}
const CURRENT:&str="SELECT x.data FROM kb_pay_latest x JOIN kb_supplier_actor a ON a.org=x.org
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role='owner' ORDER BY x.revision DESC LIMIT 4001";
const PRIOR: &str =
    "SELECT e.actor,e.fingerprint FROM kb_pay_event e JOIN kb_supplier_actor a ON a.org=e.org
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role='owner' AND e.id=?4";
impl Desk<'_> {
    async fn load(&self) -> Result<Option<Book>> {
        let db = self.db;
        let rows = db
            .batch(vec![
                query(db, include_str!("read.sql"), &self.keys)?,
                query(db, include_str!("orders.sql"), &self.keys)?,
                query(db, CURRENT, &self.keys)?,
            ])
            .await?;
        let Some(mut scope) = rows[0].results::<Value>()?.into_iter().next() else {
            return Ok(None);
        };
        let org = self.keys[2];
        let tenant = partner::tenant(self.env, org);
        if tenant.as_deref() != scope["tenant"].as_str() {
            scope["tenant"] = Value::Null
        }
        let mut orders = rows[1].results::<Value>()?;
        let records = rows[2].results::<Value>()?;
        if orders.len() > 2000 || records.len() > 4000 {
            return Err(worker::Error::RustError("PAYABLE_LIMIT".into()));
        }
        let mut config = BTreeMap::new();
        if !scope["tenant"].is_null() {
            for o in &mut orders {
                if o["_valid"] == 1
                    && o["_status"] == "confirmed"
                    && o["mode"] != "manual"
                    && o["currency"] == "USD"
                {
                    let key = t(o, "supplier").to_owned();
                    let v = config
                        .entry(key.clone())
                        .or_insert_with(|| partner::available(self.env, org, &key, "USD"));
                    if let Some(v) = v {
                        o["partner"] = v.clone()
                    }
                }
            }
        }
        let mut data = vec![];
        for r in records {
            data.push(serde_json::from_str(t(&r, "data"))?)
        }
        Book::load(scope, orders, data)
            .map(Some)
            .map_err(|e| worker::Error::RustError(e.into()))
    }
    async fn prior(&self, id: &str, uid: &Value, fp: &str) -> Result<Option<bool>> {
        let [h, d, org] = self.keys;
        Ok(query(self.db, PRIOR, &[h, d, org, id])?
            .first::<Value>(None)
            .await?
            .map(|x| x["actor"] == *uid && x["fingerprint"] == fp))
    }
    async fn write(&self, e: &Value, fp: &str) -> Result<bool> {
        let [h, d, org] = self.keys;
        if e["data"].to_string().len() > 131072 {
            return Ok(false);
        }
        let payload = e.to_string();
        match query(
            self.db,
            include_str!("commit.sql"),
            &[h, d, org, &payload, fp],
        )?
        .first::<Value>(None)
        .await
        {
            Ok(row) => Ok(row.is_some()),
            Err(x)
                if ["PAY_CASH_", "PAY_FUNDS_", "PAY_LEDGER_"]
                    .iter()
                    .any(|code| x.to_string().contains(code)) =>
            {
                Ok(false)
            }
            Err(x) => Err(x),
        }
    }
    async fn latest(&self) -> Result<Response> {
        match self.load().await? {
            Some(b) => output(b.view()),
            None => fail(403, "ACCESS_DENIED"),
        }
    }
    async fn reserve(&self, b: &Book, q: &Value) -> Check<Value> {
        let mut p = b.payment(t(q, "paymentID"))?;
        require(
            p["channel"] == "kepler"
                && p["status"] == "preparing"
                && !b.scope["tenant"].is_null()
                && p["_pin"]["tenant"] == b.scope["tenant"],
        )?;
        let ids = lines(&p)?;
        let result = partner::reserve(self.env, self.keys[2], &p["_pin"]).await?;
        p["_pin"] = result;
        p["status"] = json!("reserved");
        b.event(q, "reserve", p, &ids)
    }
    async fn prepare(&self, b: &Book, q: &Value) -> Check<Value> {
        let org = self.keys[2];
        match t(q, "action") {
            "invoice" | "defer" => b.invoice(q),
            "allocate" | "refund" => b.adjust(q),
            "pay" => {
                let mut e = b.pay(q)?;
                if e["kind"] == "hold" {
                    let pin = partner::pin(
                        self.env,
                        org,
                        t(q, "supplier"),
                        "USD",
                        t(q, "id"),
                        n(q, "amountMinor"),
                        n(q, "feeMinor"),
                    )?;
                    require(
                        pin["recipient"] == q["recipient"] && pin["tenant"] == b.scope["tenant"],
                    )?;
                    e["data"]["_pin"] = pin;
                }
                Ok(e)
            }
            "retry" => self.reserve(b, q).await,
            "reconcile" | "reconcileRefund" => {
                let p = b.payment(t(q, "paymentID"))?;
                require(
                    p["channel"] == "kepler"
                        && !b.scope["tenant"].is_null()
                        && b.scope["tenant"] == p["_pin"]["tenant"],
                )?;
                let refund = if q["action"] == "reconcileRefund" {
                    require(p["status"] == "paid")?;
                    let r = list(&p, "refunds")?
                        .iter()
                        .find(|r| r["id"] == q["refundID"] && r["status"] == "pending")
                        .ok_or(STALE)?;
                    Some((t(r, "id"), n(r, "amountMinor")))
                } else {
                    require(p["status"] == "reserved")?;
                    None
                };
                let receipt =
                    partner::verify(self.env, org, &p["_pin"], t(q, "statementID"), refund).await?;
                b.verified(q, p, receipt)
            }
            _ => Err(BAD),
        }
    }
}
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
    while let Some(v) = stream.next().await {
        let bytes = v.ok()?;
        if bytes.len() > 16384usize.saturating_sub(buf.len()) {
            return None;
        }
        buf.extend(bytes)
    }
    serde_json::from_slice(&buf).ok()
}
pub(crate) async fn dispatch(
    db: &D1Database,
    env: &Env,
    keys: [&str; 3],
    req: Request,
) -> Result<Response> {
    let s = Desk { db, env, keys };
    if req.url()?.query().is_some() {
        return fail(404, "NOT_FOUND");
    }
    if req.method() == Method::Get {
        return s.latest().await;
    }
    if req.method() != Method::Post {
        return fail(405, "METHOD_NOT_ALLOWED");
    }
    let Some(mut q) = body(req).await else {
        return fail(422, BAD);
    };
    if validate(&q).is_err() {
        return fail(422, BAD);
    }
    q.sort_all_objects();
    let id = t(&q, "id");
    let fp = sha256_hex(&q.to_string());
    let Some(b) = s.load().await? else {
        return fail(403, "ACCESS_DENIED");
    };
    match s.prior(id, &b.scope["uid"], &fp).await? {
        Some(true) => return s.latest().await,
        Some(false) => return fail(409, "PAYABLE_KEY_REUSED"),
        None => (),
    }
    if b.scope["revision"] != q["revision"] {
        return fail(409, STALE);
    }
    let e = match s.prepare(&b, &q).await {
        Ok(e) => e,
        Err(BAD) => return fail(422, BAD),
        Err(err) => return fail(409, err),
    };
    if !s.write(&e, &fp).await? && s.prior(id, &b.scope["uid"], &fp).await? != Some(true) {
        return fail(409, STALE);
    }
    // Protect the local balance and pin the exact destination BEFORE requesting
    // a reservation. Lost responses replay the same two remote command keys.
    if e["kind"] == "hold" {
        let Some(fresh) = s.load().await? else {
            return fail(403, "ACCESS_DENIED");
        };
        if let Some(key) = next_id() {
            let cmd = json!({"id":key,"paymentID":id});
            if let Ok(r) = s.reserve(&fresh, &cmd).await {
                let _ = s.write(&r, &sha256_hex(&format!("reserve:{id}"))).await?;
            }
        }
    }
    s.latest().await
}
