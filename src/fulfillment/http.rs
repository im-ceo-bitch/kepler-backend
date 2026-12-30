use super::*;
use crate::{
    active_sale_crypto::uuid as next_id,
    active_sale_http::output,
    business_http::{fail, query},
};
use futures_util::StreamExt;
use kepler_identity::sha256_hex;
use worker::{D1Database, Env, Method, Request, Response, Result};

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
struct Desk<'a> {
    db: &'a D1Database,
    env: &'a Env,
    keys: [&'a str; 4],
}
impl Desk<'_> {
    async fn load(&self) -> Result<Option<Snapshot>> {
        let db = self.db;
        let result = db
            .batch(vec![
                query(db, include_str!("scope.sql"), &self.keys)?,
                query(db, include_str!("service.sql"), &self.keys)?,
                query(db, include_str!("orders.sql"), &self.keys)?,
            ])
            .await?;
        let Some(d) = result[0].results::<Value>()?.into_iter().next() else {
            return Ok(None);
        };
        let s = result[1].results::<Value>()?;
        let mut rows = result[2].results::<Value>()?;
        let mut rates = BTreeMap::new();
        for o in &mut rows {
            let key = t(o, "supplier").to_owned();
            let tariff = rates.entry(key.clone()).or_insert_with(|| {
                crate::payables::managed_terms(self.env, self.keys[2], &key, t(&d, "tenant"))
            });
            if let Some(v) = tariff {
                o["tariff"] = v.clone()
            }
        }
        Snapshot::build(|s| sha256_hex(s), d, s, rows)
            .map(Some)
            .map_err(|e| worker::Error::RustError(e.into()))
    }
    async fn replay(&self, id: &str, fp: &str) -> Result<Option<bool>> {
        let [h, d, org, dep] = self.keys;
        Ok(query(self.db,"SELECT e.fingerprint FROM kb_fulfillment_event e JOIN kb_supplier_actor a ON a.org=e.org AND a.uid=e.actor
    WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND e.departure=?4 AND a.role='owner' AND e.id=?5",&[h,d,org,dep,id])?
    .first::<Value>(None).await?.map(|x|x["fingerprint"]==fp))
    }
    async fn latest(&self) -> Result<Response> {
        match self.load().await? {
            Some(b) => output(b.view),
            None => fail(403, "ACCESS_DENIED"),
        }
    }
}
pub(crate) async fn dispatch(
    db: &D1Database,
    env: &Env,
    keys: [&str; 4],
    req: Request,
) -> Result<Response> {
    let desk = Desk { db, env, keys };
    if req.url()?.query().is_some() {
        return fail(404, "NOT_FOUND");
    }
    if req.method() == Method::Get {
        return desk.latest().await;
    }
    if req.method() != Method::Post {
        return fail(405, "METHOD_NOT_ALLOWED");
    }
    let Some(mut q) = body(req).await else {
        return fail(422, INVALID);
    };
    if !validate(&q) {
        return fail(422, INVALID);
    }
    q.sort_all_objects();
    let fp = sha256_hex(&q.to_string());
    let id = t(&q, "id");
    let Some(snapshot) = desk.load().await? else {
        return fail(403, "ACCESS_DENIED");
    };
    if let Some(same) = desk.replay(id, &fp).await? {
        return if same {
            desk.latest().await
        } else {
            fail(409, CHANGED)
        };
    }
    let mut data = match snapshot.prepare(&q) {
        Ok(d) => d,
        Err(e) => return fail(409, e),
    };
    if let Some(items) = data.get_mut("orders").and_then(Value::as_array_mut) {
        for item in items {
            let Some(key) = next_id() else {
                return fail(503, "PROVIDER_UNAVAILABLE");
            };
            item["command"] = json!(key);
        }
    }
    let [h, d, org, dep] = keys;
    let written = query(
        db,
        include_str!("commit.sql"),
        &[h, d, org, dep, id, t(&q, "action"), &fp, &data.to_string()],
    )?
    .first::<Value>(None)
    .await;
    match written {
        Ok(Some(_)) => desk.latest().await,
        Ok(None) if desk.replay(id, &fp).await? == Some(true) => desk.latest().await,
        Ok(None) => fail(409, CHANGED),
        Err(e) if e.to_string().contains(CHANGED) => fail(409, CHANGED),
        Err(e) => Err(e),
    }
}
