use super::*;
use crate::{
    active_sale_http::output,
    business_http::{fail, query},
};
use futures_util::StreamExt;
use kepler_identity::sha256_hex;
use worker::{D1Database, Method, Request, Response, Result};

const ACCESS:&str="SELECT uid,org,role,verified,name,unixepoch() AS now FROM kb_supplier_actor WHERE hash=?1 AND device=?2 AND org=?3";
const CATALOG: &str = include_str!("catalog.sql");
const USAGE: &str = include_str!("usage.sql");
const PUBLISH: &str = include_str!("publish.sql");
const COMMIT: &str = include_str!("commit.sql");
const ORDERS:&str="SELECT o.data FROM kb_supplier_actor a JOIN kb_supply_order o ON a.org IN(o.agency,o.supplier)
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 ORDER BY o.seq DESC LIMIT 101 OFFSET CAST(?4 AS INTEGER)";
const DETAIL: &str =
    "SELECT o.data FROM kb_supplier_actor a JOIN kb_supply_order o ON a.org IN(o.agency,o.supplier)
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND o.id=?4";
const PRIOR: &str =
    "SELECT x.id,x.actor,x.fingerprint FROM kb_supply_log x JOIN kb_supplier_actor a ON a.org=x.org
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND x.command=?4";
const EDITION:&str="SELECT latest.data,c.fingerprint,c.actor FROM kb_supply_catalog c JOIN kb_supply_stock latest ON latest.id=c.id
 JOIN kb_supplier_actor a ON a.org=c.supplier WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role='owner'
 AND c.id=?4 AND c.revision=CAST(?5 AS INTEGER)";
const TRIP:&str="SELECT planRevision,bookRevision FROM kb_supply_departure d
 WHERE org=?1 AND departure=?2 AND EXISTS(SELECT 1 FROM json_each(d.groups) g WHERE json_extract(g.value,'$.id')=?3)
 AND startDay<=CAST(?4 AS INTEGER) AND endDay>=CAST(?5 AS INTEGER)+(?6='hotel')";
const RATE: &str = "SELECT * FROM kb_departure_rate WHERE org=?1 AND id=?2";
const STOCK: &str =
    "SELECT l.data FROM kb_supply_stock l JOIN kb_supplier_company c ON c.id=l.supplier
 JOIN kb_supplier_company b ON b.id=?1 AND b.enabled=1 AND b.verified=1 AND b.owner<>c.owner
 WHERE l.id=?2 AND c.enabled=1 AND c.verified=1 AND c.name=json_extract(l.data,'$.supplierName')";
const LIMIT: usize = 32768;

struct Scope<'a> {
    db: &'a D1Database,
    keys: [&'a str; 3],
}
struct Calculation {
    spec: Value,
    trip: Value,
    rate: Value,
    stock: Value,
    quote: Value,
}
fn fingerprint(v: &Value) -> String {
    let mut c = v.clone();
    c.sort_all_objects();
    sha256_hex(&c.to_string())
}
fn from_row(row: &Value) -> Result<Value> {
    Ok(serde_json::from_str(s(row, "data"))?)
}
fn reject(e: &str) -> Result<Response> {
    match e {
        "INVALID_SUPPLY_FIELDS" | "SUPPLY_AMOUNT_LIMIT" => fail(422, e),
        _ => fail(409, e),
    }
}
fn envelope(a: &Value) -> Value {
    json!({"ok":true,"org":a["org"],"uid":a["uid"],"owner":a["role"]=="owner","verified":a["verified"]==1,"now":a["now"]})
}
impl Scope<'_> {
    async fn actor(&self) -> Result<Option<Value>> {
        query(self.db, ACCESS, &self.keys)?
            .first::<Value>(None)
            .await
    }
    async fn calendar(&self, id: &str) -> Result<Response> {
        let [h, d, org] = self.keys;
        let args = [h, d, org, id];
        const MINE: &str =
            "SELECT s.data FROM kb_supply_stock s JOIN kb_supplier_actor a ON s.supplier=a.org
            WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND s.id=?4";
        let results = self
            .db
            .batch(vec![
                query(self.db, ACCESS, &self.keys)?,
                query(self.db, MINE, &args)?,
                query(self.db, include_str!("calendar.sql"), &args)?,
            ])
            .await?;
        let Some(actor) = results[0].results::<Value>()?.into_iter().next() else {
            return fail(403, "ACCESS_DENIED");
        };
        let Some(row) = results[1].results::<Value>()?.into_iter().next() else {
            return fail(404, "STOCK_NOT_FOUND");
        };
        let stock = from_row(&row)?;
        let totals = results[2]
            .results::<Value>()?
            .into_iter()
            .map(|v| (n(&v, "day"), v))
            .collect::<std::collections::BTreeMap<_, _>>();
        let mut days = Vec::new();
        for day in n(&stock, "startDay")..=n(&stock, "endDay") {
            let rule = rate_at(&stock, day);
            let capacity = n(rule, "capacity");
            let used = totals.get(&day).unwrap_or(&Value::Null);
            let held = n(used, "held").max(0);
            let committed = n(used, "committed").max(0);
            days.push(
                json!({"day":day,"capacity":capacity,"held":held,"committed":committed,
             "available":(capacity-held-committed).max(0),"tariffMinor":rule["tariffMinor"]}),
            );
        }
        let mut out = envelope(&actor);
        out["stock"] = stock;
        out["days"] = Value::Array(days);
        output(out)
    }
    async fn list(&self, stock: bool, page: u32) -> Result<Response> {
        let [h, d, org] = self.keys;
        let sql = if stock { CATALOG } else { ORDERS };
        let rows = self
            .db
            .batch(vec![
                query(self.db, ACCESS, &self.keys)?,
                query(self.db, sql, &[h, d, org, &(page * 100).to_string()])?,
            ])
            .await?;
        let Some(a) = rows[0].results::<Value>()?.into_iter().next() else {
            return fail(403, "ACCESS_DENIED");
        };
        let all = rows[1].results::<Value>()?;
        let mut result = envelope(&a);
        result["more"] = json!(all.len() > 100);
        result["items"] = Value::Array(
            all.iter()
                .take(100)
                .map(from_row)
                .collect::<Result<Vec<_>>>()?,
        );
        output(result)
    }

    async fn order(&self, id: &str) -> Result<Option<Value>> {
        let [h, d, org] = self.keys;
        query(self.db, DETAIL, &[h, d, org, id])?
            .first::<Value>(None)
            .await?
            .as_ref()
            .map(from_row)
            .transpose()
    }

    async fn receipt(&self, id: &str) -> Result<Response> {
        let [h, d, org] = self.keys;
        let result = self
            .db
            .batch(vec![
                query(self.db, ACCESS, &self.keys)?,
                query(self.db, DETAIL, &[h, d, org, id])?,
            ])
            .await?;
        let Some(a) = result[0].results::<Value>()?.into_iter().next() else {
            return fail(403, "ACCESS_DENIED");
        };
        let Some(row) = result[1].results::<Value>()?.into_iter().next() else {
            return fail(404, "ORDER_NOT_FOUND");
        };
        let mut out = envelope(&a);
        out["order"] = from_row(&row)?;
        output(out)
    }

    async fn publish(&self, a: &Value, mut input: Value) -> Result<Response> {
        if a["role"] != "owner" || a["verified"] != 1 {
            return fail(403, "SUPPLIER_VERIFICATION_REQUIRED");
        }
        if !valid_stock(&input) {
            return reject(INVALID);
        }
        let [h, d, org] = self.keys;
        let fp = fingerprint(&input);
        let revision = n(&input, "revision") + 1;
        input["revision"] = json!(revision);
        input["supplier"] = json!(org);
        input["supplierName"] = a["name"].clone();
        query(self.db, PUBLISH, &[h, d, org, &input.to_string(), &fp])?
            .first::<Value>(None)
            .await?;
        let Some(row) = query(
            self.db,
            EDITION,
            &[h, d, org, s(&input, "id"), &revision.to_string()],
        )?
        .first::<Value>(None)
        .await?
        else {
            return reject("STOCK_CONFLICT");
        };
        if row["fingerprint"] != fp || row["actor"] != a["uid"] {
            return reject("STOCK_CONFLICT");
        }
        let mut out = envelope(a);
        out["stock"] = from_row(&row)?;
        output(out)
    }

    // The caller can request a calculation only for their own business or,
    // when quoting, for the buyer already pinned to an authorized order.
    async fn calculate(
        &self,
        agency: &str,
        mut spec: Value,
        now: i64,
        extra: Option<i64>,
    ) -> Result<Check<Calculation>> {
        if !valid_spec(&spec) {
            return Ok(Err(INVALID));
        }
        let start = spec["startDay"].to_string();
        let end = spec["endDay"].to_string();
        let args = [
            agency,
            s(&spec, "departure"),
            s(&spec, "groupID"),
            &start,
            &end,
            s(&spec, "component"),
        ];
        let rows = self
            .db
            .batch(vec![
                query(self.db, TRIP, &args)?,
                query(self.db, RATE, &[agency, s(&spec, "contractID")])?,
                query(self.db, STOCK, &[agency, s(&spec, "listingID")])?,
            ])
            .await?;
        let first = |index: usize| -> Result<Value> {
            Ok(rows[index]
                .results::<Value>()?
                .into_iter()
                .next()
                .unwrap_or(Value::Null))
        };
        let trip = first(0)?;
        if trip.is_null() {
            return Ok(Err("SUPPLY_DEPARTURE_CHANGED"));
        }
        let rate = first(1)?;
        let row = first(2)?;
        let stock = if row.is_null() {
            Value::Null
        } else {
            from_row(&row)?
        };
        if extra.is_some() {
            spec["listingRevision"] = stock["revision"].clone();
        }
        let root = rate["importID"].as_str().unwrap_or_else(|| s(&rate, "id"));
        let usage = query(
            self.db,
            USAGE,
            &[s(&spec, "listingID"), agency, root, &start, &end],
        )?
        .all()
        .await?
        .results::<Value>()?;
        let pricing = Pricing {
            stock: &stock,
            contract: &rate,
            usage: &usage,
            now,
        };
        let mut quote = match pricing.calculate(&spec, extra) {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        // Bind every price input, scope and departure revision. Occupancy is
        // deliberately volatile: a successful commit, not this hash, spends stock.
        quote["token"] = json!(fingerprint(&json!([
            "iumrah.supply.v1",
            agency,
            spec,
            trip,
            stock,
            rate,
            extra
        ])));
        Ok(Ok(Calculation {
            spec,
            trip,
            rate,
            stock,
            quote,
        }))
    }

    async fn preview(&self, a: &Value, input: Value) -> Result<Response> {
        let result = match self
            .calculate(self.keys[2], input, n(a, "now"), None)
            .await?
        {
            Ok(v) => v,
            Err(e) => return reject(e),
        };
        let Some(live) = self.actor().await? else {
            return fail(403, "ACCESS_DENIED");
        };
        if live["uid"] != a["uid"] {
            return fail(403, "ACCESS_DENIED");
        }
        let mut out = envelope(&live);
        out["quote"] = result.quote;
        output(out)
    }

    async fn prior(&self, cmd: &Value) -> Result<Option<Value>> {
        let [h, d, org] = self.keys;
        query(self.db, PRIOR, &[h, d, org, s(cmd, "id")])?
            .first::<Value>(None)
            .await
    }
    async fn change(&self, a: &Value, target: Option<&str>, mut c: Value) -> Result<Response> {
        if !valid_command(&c, target.is_none()) {
            return reject(INVALID);
        }
        let id = target.unwrap_or_else(|| s(&c, "id")).to_owned();
        let org = self.keys[2];
        let now = n(a, "now");
        let fp = fingerprint(&json!([id, c]));
        let same =
            |row: &Value| row["id"] == id && row["actor"] == a["uid"] && row["fingerprint"] == fp;
        if let Some(row) = self.prior(&c).await? {
            if same(&row) {
                return self.receipt(&id).await;
            }
            return reject(CONFLICT);
        }
        let next = if target.is_none() {
            let calc = match self.calculate(org, c["spec"].clone(), now, None).await? {
                Ok(v) => v,
                Err(e) => return reject(e),
            };
            c["planRevision"] = calc.trip["planRevision"].clone();
            c["bookRevision"] = calc.trip["bookRevision"].clone();
            start_order(&c, a, &calc.stock, &calc.rate, &calc.quote, now)
        } else {
            let Some(old) = self.order(&id).await? else {
                return fail(404, "ORDER_NOT_FOUND");
            };
            let offer = if c["action"] == "quote" {
                if old["supplier"] != org
                    || old["status"] != "requested"
                    || old["revision"] != c["revision"]
                {
                    return reject(CONFLICT);
                }
                let calc = match self
                    .calculate(
                        s(&old, "agency"),
                        old["spec"].clone(),
                        now,
                        Some(n(&c, "tariffMinor")),
                    )
                    .await?
                {
                    Ok(v) => v,
                    Err(e) => return reject(e),
                };
                Some((calc.spec, calc.quote))
            } else {
                None
            };
            transition(&old, &c, org, now, offer)
        };
        if let Ok(order) = &next {
            query(
                self.db,
                COMMIT,
                &[
                    self.keys[0],
                    self.keys[1],
                    org,
                    &order.to_string(),
                    &c.to_string(),
                    &fp,
                ],
            )?
            .first::<Value>(None)
            .await?;
        }
        // Includes a second device racing us with the same idempotency key.
        if self.prior(&c).await?.as_ref().is_some_and(same) {
            return self.receipt(&id).await;
        }
        // Do this diagnostic read only on a failed write. The atomic decision
        // lives in commit.sql, including a concurrent revocation or mode change.
        if let Ok(order) = &next {
            let supplier = s(order, "supplier");
            let spec = &order["spec"];
            if !supplier.is_empty()
                && matches!(s(&c, "action"), "hold" | "request" | "quote" | "submit" | "confirm")
                && query(
                    self.db,
                    "SELECT 1 AS ok FROM kb_pilot_access WHERE agency=?1 AND supplier=?2 AND departure=?3 AND component=?4",
                    &[s(order, "agency"), supplier, s(spec, "departure"), s(spec, "component")],
                )?
                .first::<Value>(None)
                .await?
                .is_none()
            {
                return fail(409, "SUPPLY_PILOT_REQUIRED");
            }
        }
        reject(next.err().unwrap_or(CONFLICT))
    }
}

pub(crate) async fn dispatch(
    db: &D1Database,
    h: &str,
    d: &str,
    org: &str,
    parts: &[&str],
    mut req: Request,
) -> Result<Response> {
    let scope = Scope {
        db,
        keys: [h, d, org],
    };
    if req.method() == Method::Get {
        let page = |raw: &str| raw.parse::<u32>().ok().filter(|v| *v <= 1_000_000);
        match parts {
            [] => return scope.list(false, 0).await,
            ["calendar", id] if identifier(id) => return scope.calendar(id).await,
            ["catalog"] => return scope.list(true, 0).await,
            ["catalog", raw] => {
                if let Some(n) = page(raw) {
                    return scope.list(true, n).await;
                }
            }
            ["page", raw] => {
                if let Some(n) = page(raw) {
                    return scope.list(false, n).await;
                }
            }
            [id] if identifier(id) => return scope.receipt(id).await,
            _ => {}
        }
        return fail(404, "NOT_FOUND");
    }
    if req.method() != Method::Post {
        return fail(404, "NOT_FOUND");
    }
    let Some(a) = scope.actor().await? else {
        return fail(403, "ACCESS_DENIED");
    };
    let Ok(mut chunks) = req.stream() else {
        return fail(400, "INVALID_JSON");
    };
    let mut body = Vec::new();
    while let Some(chunk) = chunks.next().await {
        let bytes = chunk?;
        if bytes.len() > LIMIT.saturating_sub(body.len()) {
            return fail(413, "TOO_LARGE");
        }
        body.extend_from_slice(&bytes);
    }
    let Ok(mut input) = serde_json::from_slice::<Value>(&body) else {
        return fail(400, "INVALID_JSON");
    };
    input.sort_all_objects();
    match parts {
        [] => scope.change(&a, None, input).await,
        ["catalog"] => scope.publish(&a, input).await,
        ["preview"] => scope.preview(&a, input).await,
        [id] if identifier(id) => scope.change(&a, Some(id), input).await,
        _ => fail(404, "NOT_FOUND"),
    }
}
