//! An outgoing supplier receipt never updates a family sale.
use crate::active_sale_payment_projection::{t, uuid};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
#[cfg(target_arch = "wasm32")]
mod http;
mod partner;
#[cfg(target_arch = "wasm32")]
pub(crate) use http::dispatch;
#[cfg(test)]
mod tests;

type Check<T> = Result<T, &'static str>;
const BAD: &str = "INVALID_PAYABLE_FIELDS";
const STALE: &str = "PAYABLE_CHANGED";
const INELIGIBLE: &str = "PAYABLE_ORDER_UNAVAILABLE";
const LIMIT: i64 = 500_000_000;
fn n(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or(-1)
}
fn list<'a>(v: &'a Value, k: &str) -> Check<&'a Vec<Value>> {
    v[k].as_array().ok_or(BAD)
}
fn text(s: &str, limit: usize) -> bool {
    !s.is_empty()
        && s.trim() == s
        && s.chars().count() <= limit
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
fn require(ok: bool) -> Check<()> {
    if ok {
        Ok(())
    } else {
        Err(BAD)
    }
}
fn ref_ok(s: &str) -> bool {
    (3..=64).contains(&s.len())
        && !s.to_ascii_lowercase().starts_with("iu9.")
        && !s.to_ascii_lowercase().starts_with("iu8.")
        && s.bytes()
            .all(|x| x.is_ascii_alphanumeric() || b"._/-".contains(&x))
}
fn validate(q: &Value) -> Check<()> {
    let fields: &[&str] = match t(q, "action") {
        "invoice" => &["number", "terms", "orderIDs", "channel", "dueDay"],
        "defer" => &["invoiceID", "terms", "dueDay"],
        "pay" => &[
            "supplier",
            "channel",
            "account",
            "amountMinor",
            "feeMinor",
            "recipient",
            "reference",
            "allocations",
        ],
        "allocate" => &["paymentID", "allocations"],
        "retry" => &["paymentID"],
        "reconcile" => &["paymentID", "statementID"],
        "refund" => &["paymentID", "orderID", "amountMinor", "reference"],
        "reconcileRefund" => &["paymentID", "refundID", "statementID"],
        _ => return Err(BAD),
    };
    require(
        uuid(t(q, "id"))
            && n(q, "revision") >= 0
            && q.as_object().is_some_and(|m| {
                m.iter().all(|(k, v)| {
                    !v.is_null()
                        && (matches!(k.as_str(), "action" | "id" | "revision")
                            || fields.contains(&k.as_str()))
                })
            }),
    )?;
    for k in ["paymentID", "invoiceID", "refundID", "statementID"] {
        if fields.contains(&k) {
            require(uuid(t(q, k)))?
        }
    }
    if fields.contains(&"channel") {
        require(matches!(t(q, "channel"), "kepler" | "manual"))?
    }
    if fields.contains(&"amountMinor") {
        require((1..=LIMIT).contains(&n(q, "amountMinor")))?
    }
    Ok(())
}
fn public(mut v: Value) -> Value {
    fn redact(v: &mut Value) {
        match v {
            Value::Object(m) => {
                m.retain(|k, _| !k.starts_with('_'));
                for x in m.values_mut() {
                    redact(x)
                }
            }
            Value::Array(a) => {
                for x in a {
                    redact(x)
                }
            }
            _ => (),
        }
    }
    redact(&mut v);
    v
}
struct Book {
    scope: Value,
    orders: BTreeMap<String, Value>,
    bills: Vec<Value>,
    payments: Vec<Value>,
}
impl Book {
    fn load(scope: Value, rows: Vec<Value>, records: Vec<Value>) -> Check<Self> {
        let mut orders = BTreeMap::new();
        for mut o in rows {
            let closed = o["_closed"] == 1;
            o["blocked"] = json!(
                closed
                    || o["_valid"] != 1
                    || o["currency"] != "USD"
                    || !matches!(t(&o, "_status"), "recorded" | "confirmed")
            );
            o["cancelled"] = json!(o["_status"] == "cancelled");
            o["closed"] = json!(closed);
            for k in ["paidMinor", "heldMinor", "refundedMinor"] {
                o[k] = json!(0)
            }
            orders.insert(t(&o, "id").to_owned(), o);
        }
        let (mut bills, payments): (Vec<Value>, Vec<Value>) =
            records.into_iter().partition(|v| v["orderIDs"].is_array());
        for p in &payments {
            for line in list(p, "allocations")? {
                let o = orders.get_mut(t(line, "orderID")).ok_or(STALE)?;
                let field = if p["status"] == "paid" {
                    "paidMinor"
                } else {
                    "heldMinor"
                };
                o[field] = json!(n(o, field) + n(line, "amountMinor"));
                o["refundedMinor"] = json!(n(o, "refundedMinor") + n(line, "refundedMinor"));
            }
        }
        for b in &mut bills {
            let mut sums = [0i64; 4];
            let keys = ["totalMinor", "paidMinor", "heldMinor", "refundedMinor"];
            for id in list(b, "orderIDs")? {
                let o = orders.get_mut(id.as_str().ok_or(BAD)?).ok_or(STALE)?;
                require(
                    o["invoiceID"].is_null()
                        && o["supplier"] == b["supplier"]
                        && o["currency"] == "USD",
                )?;
                o["invoiceID"] = b["id"].clone();
                for (i, k) in keys.iter().enumerate() {
                    let x = if i == 0 && o["cancelled"] == true {
                        n(o, "paidMinor")
                    } else {
                        n(o, k)
                    };
                    sums[i] = sums[i]
                        .checked_add(x)
                        .filter(|x| (0..=9_007_199_254_740_991).contains(x))
                        .ok_or(BAD)?;
                }
            }
            for (k, v) in keys.iter().zip(sums) {
                b[*k] = json!(v)
            }
        }
        Ok(Self {
            scope,
            orders,
            bills,
            payments,
        })
    }
    fn view(self) -> Value {
        let mut orders: Vec<_> = self.orders.into_values().collect();
        orders.sort_by_key(|o| std::cmp::Reverse(n(o, "_orderSeq")));
        let a = self.scope;
        public(
            json!({"ok":true,"org":a["org"],"uid":a["uid"],"revision":a["revision"],"now":a["now"],
   "cashMinor":a["cashMinor"],"bankMinor":a["bankMinor"],"orders":orders,"invoices":self.bills,"payments":self.payments}),
        )
    }
    fn payment(&self, id: &str) -> Check<Value> {
        let mut p = self
            .payments
            .iter()
            .find(|p| p["id"] == id)
            .cloned()
            .ok_or(STALE)?;
        for key in ["_manualRef", "_refundOrder", "_receipt"] {
            p.as_object_mut().ok_or(BAD)?.remove(key);
        }
        Ok(p)
    }
    fn order(&self, id: &str) -> Check<&Value> {
        self.orders.get(id).ok_or(INELIGIBLE)
    }
    fn bill(&self, id: &str) -> Check<&Value> {
        self.bills.iter().find(|p| p["id"] == id).ok_or(STALE)
    }
    fn enabled(o: &Value, channel: &str) -> bool {
        o["blocked"] == false
            && if channel == "kepler" {
                o["partner"].is_object() && o["mode"] != "manual"
            } else {
                o["mode"] != "iumrah"
            }
    }
    fn event(&self, cmd: &Value, kind: &str, data: Value, ids: &[String]) -> Check<Value> {
        let mut witness = json!({});
        for id in ids {
            let o = self.order(id)?;
            if o["closed"] == true {
                return Err(INELIGIBLE);
            }
            witness[id] = json!([o["_orderSeq"], o["_book"]]);
        }
        Ok(
            json!({"id":cmd["id"],"revision":self.scope["revision"],"tenant":self.scope["tenant"],
    "kind":kind,"amount":0,"fee":0,"data":data,"witness":witness}),
        )
    }
    fn invoice(&self, q: &Value) -> Check<Value> {
        let day = (n(&self.scope, "now") + 10800) / 86400;
        let due = n(q, "dueDay");
        require(
            (day..=day + 3650).contains(&due) && (q["terms"].is_null() || text(t(q, "terms"), 200)),
        )?;
        let new = q["action"] == "invoice";
        let mut b = if new {
            require(text(t(q, "number"), 64))?;
            json!({"id":q["id"],"number":q["number"],"orderIDs":q["orderIDs"],"channel":q["channel"]})
        } else {
            let b = self.bill(t(q, "invoiceID"))?;
            require(
                text(t(q, "terms"), 200)
                    && due > n(b, "dueDay")
                    && n(b, "paidMinor") < n(b, "totalMinor")
                    && b["heldMinor"] == 0,
            )?;
            b.clone()
        };
        let ids = list(&b, "orderIDs")?;
        require((1..=25).contains(&ids.len()))?;
        let first = self.order(ids[0].as_str().ok_or(BAD)?)?;
        let mut seen = BTreeSet::new();
        let mut total = 0;
        for v in ids {
            let id = v.as_str().ok_or(BAD)?;
            let o = self.order(id)?;
            if !seen.insert(id.to_owned())
                || !Self::enabled(o, t(&b, "channel"))
                || first["supplier"] != o["supplier"]
                || first["supplierName"] != o["supplierName"]
                || (new && !o["invoiceID"].is_null())
            {
                return Err(INELIGIBLE);
            }
            total += n(o, "totalMinor");
            require((1..=9_007_199_254_740_991).contains(&total))?;
        }
        b["supplier"] = first["supplier"].clone();
        b["_supplierName"] = first["supplierName"].clone();
        b["dueDay"] = json!(due);
        b["terms"] = q["terms"].clone();
        self.event(
            q,
            if new { "invoice" } else { "defer" },
            b,
            &seen.into_iter().collect::<Vec<_>>(),
        )
    }
    fn distribute(&self, p: &mut Value, cmd: &Value) -> Check<Vec<String>> {
        let rows = list(cmd, "allocations")?;
        let mut available = n(p, "availableMinor");
        let total = n(p, "amountMinor");
        let fee = n(p, "feeMinor");
        let mut used: i64 = list(p, "allocations")?
            .iter()
            .map(|x| n(x, "amountMinor"))
            .sum();
        require(rows.len() <= 25 && (!rows.is_empty() || cmd["action"] == "pay"))?;
        let mut seen = BTreeSet::new();
        for x in rows {
            let id = t(x, "orderID");
            let o = self.order(id)?;
            let b = self.bill(t(o, "invoiceID"))?;
            require(x.as_object().is_some_and(|m| m.len() == 2) && seen.insert(id.to_owned()))?;
            if !Self::enabled(o, t(p, "channel"))
                || p["supplier"] != o["supplier"]
                || p["channel"] != b["channel"]
                || o["supplierName"] != p["_supplierName"]
                || (p["channel"] == "kepler" && p["recipient"] != o["partner"]["recipient"])
            {
                return Err(INELIGIBLE);
            }
            let part = n(x, "amountMinor");
            if part <= 0
                || part > available
                || part > n(o, "totalMinor") - n(o, "paidMinor") - n(o, "heldMinor")
            {
                return Err("PAYABLE_ALLOCATION_EXCEEDED");
            }
            // Incremental floor differences preserve the exact commission even if an
            // advance is drawn over multiple commands and later trips are closed.
            let add = (used + part) * fee / total - used * fee / total;
            used += part;
            available -= part;
            let lines = p["allocations"].as_array_mut().ok_or(BAD)?;
            if let Some(line) = lines.iter_mut().find(|l| l["orderID"] == id) {
                line["amountMinor"] = json!(n(line, "amountMinor") + part);
                line["_fee"] = json!(n(line, "_fee") + add);
            } else {
                require(lines.len() < 250)?;
                lines.push(json!({"orderID":id,"amountMinor":part,"refundedMinor":0,"_fee":add}));
            }
        }
        if cmd["action"] == "pay" && !rows.is_empty() {
            require(available == 0)?
        }
        p["availableMinor"] = json!(available);
        Ok(seen.into_iter().collect())
    }
    fn pay(&self, q: &Value) -> Check<Value> {
        let online = q["channel"] == "kepler";
        let account = t(q, "account");
        let amount = n(q, "amountMinor");
        let fee = n(q, "feeMinor");
        require(
            matches!(account, "cash" | "bank")
                && (0..=LIMIT - amount).contains(&fee)
                && (account == "bank" || (!online && fee == 0)),
        )?;
        if amount + fee
            > n(
                &self.scope,
                if account == "cash" {
                    "cashMinor"
                } else {
                    "bankMinor"
                },
            )
        {
            return Err("PAYABLE_FUNDS_UNAVAILABLE");
        }
        let source = self
            .orders
            .values()
            .find(|o| o["supplier"] == q["supplier"] && Self::enabled(o, t(q, "channel")))
            .ok_or(INELIGIBLE)?;
        if online {
            let tariff = &source["partner"];
            require(
                q["reference"].is_null()
                    && q["recipient"] == tariff["recipient"]
                    && fee == n(tariff, "fixMinor") + (amount * n(tariff, "feeBps") + 9999) / 10000,
            )?;
        } else {
            require(q["recipient"] == source["supplierName"] && ref_ok(t(q, "reference")))?
        }
        let mut p = json!({"id":q["id"],"supplier":q["supplier"],"_supplierName":source["supplierName"],
    "amountMinor":amount,"feeMinor":fee,"refunds":[],"allocations":[],"refundedMinor":0,
    "availableMinor":amount,"account":account,"channel":q["channel"],"created":self.scope["now"],
    "reference":q["reference"],"_manualRef":q["reference"],"recipient":q["recipient"],
    "status":if online{"preparing"}else{"paid"}});
        let mut orders = self.distribute(&mut p, q)?;
        if orders.is_empty() {
            orders.push(t(source, "id").to_owned())
        }
        if online {
            p["availableMinor"] = json!(0)
        }
        let mut e = self.event(q, if online { "hold" } else { "pay" }, p, &orders)?;
        self.money(&mut e, amount, fee, q["reference"].clone());
        Ok(e)
    }
    fn money(&self, e: &mut Value, amount: i64, fee: i64, reference: Value) {
        e["amount"] = json!(amount);
        e["fee"] = json!(fee);
        if e["data"]["account"] == "bank" {
            e["account"] = json!("bank");
            e["bankRef"] = reference;
        } else {
            e["account"] = self.scope["uid"].clone()
        }
    }
    fn adjust(&self, q: &Value) -> Check<Value> {
        let mut p = self.payment(t(q, "paymentID"))?;
        if p["status"] != "paid"
            || list(&p, "refunds")?
                .iter()
                .any(|r| r["status"] == "pending")
        {
            return Err(STALE);
        }
        if q["action"] == "allocate" {
            let ids = self.distribute(&mut p, q)?;
            return self.event(q, "allocate", p, &ids);
        }
        let amount = n(q, "amountMinor");
        let online = p["channel"] == "kepler";
        require(
            list(&p, "refunds")?.len() < 128
                && if online {
                    q["reference"].is_null()
                } else {
                    ref_ok(t(q, "reference"))
                },
        )?;
        let mut ids = vec![];
        if q["orderID"].is_null() {
            require(amount <= n(&p, "availableMinor"))?;
            p["availableMinor"] = json!(n(&p, "availableMinor") - amount);
        } else {
            let line = list(&p, "allocations")?
                .iter()
                .find(|l| l["orderID"] == q["orderID"])
                .ok_or(INELIGIBLE)?;
            require(amount <= n(line, "amountMinor") - n(line, "refundedMinor"))?;
            ids.push(t(q, "orderID").to_owned());
        }
        let item = json!({"id":q["id"],"amountMinor":amount,"orderID":q["orderID"],"status":"pending","created":self.scope["now"]});
        p["refunds"].as_array_mut().ok_or(BAD)?.push(item);
        if online {
            return self.event(q, "requestRefund", p, &ids);
        }
        p["_manualRef"] = q["reference"].clone();
        self.credit(q, p, t(q, "id"), q["reference"].clone())
    }
    fn credit(&self, q: &Value, mut p: Value, id: &str, reference: Value) -> Check<Value> {
        let r = p["refunds"]
            .as_array_mut()
            .ok_or(BAD)?
            .iter_mut()
            .find(|r| r["id"] == id && r["status"] == "pending")
            .ok_or(STALE)?;
        r["status"] = json!("received");
        r["reference"] = reference.clone();
        let amount = n(r, "amountMinor");
        let mut ids = vec![];
        if let Some(order) = r["orderID"].as_str().map(String::from) {
            let l = p["allocations"]
                .as_array_mut()
                .ok_or(BAD)?
                .iter_mut()
                .find(|x| x["orderID"] == order)
                .ok_or(STALE)?;
            require(n(l, "refundedMinor") + amount <= n(l, "amountMinor"))?;
            l["refundedMinor"] = json!(n(l, "refundedMinor") + amount);
            p["_refundOrder"] = json!(order);
            ids.push(order);
        }
        p["refundedMinor"] = json!(n(&p, "refundedMinor") + amount);
        let mut e = self.event(q, "refund", p, &ids)?;
        self.money(&mut e, amount, 0, reference);
        Ok(e)
    }
    fn verified(&self, q: &Value, mut p: Value, receipt: Value) -> Check<Value> {
        let key = receipt["bankRef"].clone();
        p["_receipt"] = receipt;
        if q["action"] == "reconcileRefund" {
            return self.credit(q, p, t(q, "refundID"), key);
        }
        require(p["status"] == "reserved")?;
        p["status"] = json!("paid");
        p["reference"] = key.clone();
        let amount = n(&p, "amountMinor");
        let fee = n(&p, "feeMinor");
        let ids = lines(&p)?;
        if ids.is_empty() {
            p["availableMinor"] = json!(amount)
        }
        let mut e = self.event(q, "pay", p, &ids)?;
        self.money(&mut e, amount, fee, key);
        Ok(e)
    }
}
fn lines(p: &Value) -> Check<Vec<String>> {
    Ok(list(p, "allocations")?
        .iter()
        .map(|x| t(x, "orderID").to_owned())
        .collect())
}

/// Reuse the exact same sandbox allowlist and pricing as the eventual payment.
#[cfg(target_arch = "wasm32")]
pub(crate) fn managed_terms(env:&worker::Env,org:&str,supplier:&str,tenant:&str)->Option<Value>{
    if tenant.is_empty() || partner::tenant(env,org).as_deref()!=Some(tenant){return None;}
    partner::available(env,org,supplier,"USD")
}
