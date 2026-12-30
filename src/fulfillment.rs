//! Owner-controlled release of orders for a managed departure. Neither a task
//! flag nor an outgoing request is evidence of a supplier confirmation.
use crate::active_sale_payment_projection::{t, uuid};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[cfg(target_arch = "wasm32")]
mod http;
#[cfg(target_arch = "wasm32")]
pub(crate) use http::dispatch;
#[cfg(test)]
mod tests;

const INVALID: &str = "INVALID_FULFILLMENT";
const CHANGED: &str = "FULFILLMENT_CHANGED";
const BLOCKED: &str = "FULFILLMENT_BLOCKED";
const CAP: i64 = 9_007_199_254_740_991;
type Check<T> = Result<T, &'static str>;
fn n(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or_default()
}
fn fields(v: &Value, keys: &[&str]) -> Value {
    let mut x = json!({});
    for &key in keys {
        x[key] = v[key].clone()
    }
    x
}
fn plus(a: i64, b: i64) -> Check<i64> {
    a.checked_add(b)
        .filter(|x| (0..=CAP).contains(x))
        .ok_or(BLOCKED)
}
fn validate(q: &Value) -> bool {
    let extra = match t(q, "action") {
        "limit"
            if q["limitMinor"]
                .as_i64()
                .is_some_and(|x| (0..=CAP).contains(&x)) =>
        {
            1
        }
        "approve" if uuid(t(q, "orderID")) => 1,
        "run" => 0,
        _ => return false,
    };
    let w = t(q, "witness");
    uuid(t(q, "id"))
        && w.len() == 64
        && w.bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
        && q.as_object().is_some_and(|o| o.len() == 3 + extra)
}

struct Snapshot {
    raw: Value,
    view: Value,
    items: Vec<Value>,
}
fn mandatory(o: &Value) -> bool {
    matches!(
        t(o, "status"),
        "confirmed" | "pending" | "cancelPending" | "recorded"
    )
}
fn fee(o: &Value) -> Option<i64> {
    let p = &o["tariff"];
    if !p.is_object() {
        return None;
    }
    let amount = n(o, "totalMinor") as i128;
    let charge = (amount * n(p, "feeBps") as i128 + 9999) / 10000 + n(p, "fixMinor") as i128;
    (0..=CAP as i128).contains(&charge).then_some(charge as i64)
}
fn due(o: &Value, now: i64) -> i64 {
    let gross = if now >= n(o, "paymentAt") {
        n(o, "totalMinor")
    } else {
        n(o, "depositMinor")
    };
    (gross - n(o, "paidMinor") - n(o, "heldMinor")).max(0)
}
fn issue(d: &Value, s: &Value, o: &Value, will_fit: bool, funded: bool) -> &'static str {
    let now = n(d, "now");
    if d["valid"] != 1 {
        return "plan";
    }
    if s["assignee"].is_null() {
        return "unassigned";
    }
    if o["status"] == "recorded" {
        return "manual";
    }
    if o["status"] == "cancelPending" {
        return "cancelPending";
    }
    if o["currency"] != "USD" || d["currency"] != "USD" {
        return "currency";
    }
    if o["verified"] != 1 {
        return "supplier";
    }
    if o["status"] == "requested" {
        return "quote";
    }
    if o["status"] == "pending" {
        return "confirmation";
    }
    if o["status"] == "confirmed" {
        if o["feeCap"].is_null() || o["reference"].is_null() {
            return "supplier";
        }
        if !will_fit {
            return "limit";
        }
        if n(o, "heldMinor") > 0 {
            return "payment";
        }
        if due(o, now) > 0 {
            return if now >= n(o, "paymentAt") {
                "payment"
            } else {
                "deposit"
            };
        }
        if s["confirmed"] != true {
            return "quantity";
        }
        if matches!(t(s, "component"), "hotel" | "visa" | "flight")
            && n(s, "documents") < n(s, "people")
        {
            return "documents";
        }
        return "ready";
    }
    if t(d, "phase") != "planned" {
        return "plan";
    }
    if !matches!(t(o, "status"), "held" | "quoted") || n(o, "expires") <= now {
        return "expired";
    }
    if n(s, "dueDay") < (now + 10800) / 86400 {
        return "deadline";
    }
    if fee(o).is_none() {
        return "channel";
    }
    // Guaranteed stock beyond the named order needs a separately funded agreement.
    if n(o, "commitmentMinor") > n(o, "totalMinor") {
        return "policy";
    }
    if !will_fit {
        return "limit";
    }
    if o["approved"] != 1 {
        if n(o, "totalMinor") > n(o, "initialMinor") {
            return "price";
        }
        if n(o, "cancelAt") <= now {
            return "cancellation";
        }
    }
    if !funded {
        return "funds";
    }
    "eligible"
}
impl Snapshot {
    fn build(
        sha256_hex: impl Fn(&str) -> String,
        d: Value,
        mut services: Vec<Value>,
        orders: Vec<Value>,
    ) -> Check<Self> {
        if orders.len() > 500 || services.len() > 400 {
            return Err(BLOCKED);
        }
        let now = n(&d, "now");
        let mut committed = 0;
        let mut need = n(&d, "otherDue");
        let mut rows = BTreeMap::new();
        for (i, s) in services.iter_mut().enumerate() {
            rows.insert(
                (t(s, "groupID").to_string(), t(s, "component").to_string()),
                i,
            );
            s["required"] = json!(n(s, "people") > 0);
            s["confirmed"] = json!(s["confirmed"] == 1);
            s["orders"] = json!([]);
        }
        for o in orders
            .iter()
            .filter(|o| mandatory(o) && o["currency"] == "USD")
        {
            committed = plus(
                committed,
                plus(n(o, "totalMinor"), n(o, "feeCap").max(n(o, "charged")))?,
            )?;
            let balance = due(o, now);
            if balance > 0 {
                need = plus(
                    need,
                    plus(balance, (n(o, "feeCap") - n(o, "charged")).max(0))?,
                )?
            }
        }
        let ceiling = n(&d, "limitMinor").min(n(&d, "budgetMinor"));
        let mut planned = committed;
        let mut available = n(&d, "bankMinor") - need;
        let mut items = vec![];
        let mut ready = d["ready"] == 1;
        for o in &orders {
            let index = *rows
                .get(&(t(o, "group_id").to_string(), t(o, "component").to_string()))
                .ok_or(CHANGED)?;
            let service = &mut services[index];
            let charges = if mandatory(o) {
                n(o, "feeCap").max(n(o, "charged"))
            } else {
                fee(o).unwrap_or(0)
            };
            let price = plus(n(o, "totalMinor"), charges)?;
            let deposit = due(o, now);
            let immediate = if deposit > 0 {
                plus(deposit, charges)?
            } else {
                0
            };
            let fits = if mandatory(o) {
                committed <= ceiling
            } else {
                price <= ceiling - planned
            };
            let reason = issue(&d, service, o, fits, immediate <= available);
            if reason == "eligible" {
                planned += price;
                available -= immediate;
            }
            if matches!(reason, "eligible" | "funds") {
                need = plus(need, immediate)?
            }
            if reason != "ready" {
                ready = false
            }
            let mut row = fields(
                o,
                &[
                    "id",
                    "status",
                    "supplierName",
                    "title",
                    "currency",
                    "reference",
                    "totalMinor",
                    "initialMinor",
                    "depositMinor",
                    "paidMinor",
                    "paymentAt",
                    "cancelAt",
                    "expires",
                ],
            );
            row["approved"] = json!(o["approved"] == 1);
            row["feeMinor"] = json!(charges);
            row["issue"] = json!(reason);
            service["orders"].as_array_mut().ok_or(BLOCKED)?.push(row);
            if matches!(reason, "price" | "cancellation" | "eligible") {
                items.push(json!({"id":o["id"],"revision":o["revision"],"token":o["token"],"amount":o["totalMinor"],"fee":charges,"due":now>=n(o,"paymentAt"),"issue":reason}))
            }
        }
        for s in &services {
            if s["required"] == true
                && (s["confirmed"] != true
                    || (matches!(t(s, "component"), "flight" | "hotel" | "visa")
                        && n(s, "documents") < n(s, "people")))
            {
                ready = false
            }
        }
        let mut view = fields(
            &d,
            &[
                "org",
                "uid",
                "name",
                "departure",
                "currency",
                "phase",
                "budgetMinor",
                "limitMinor",
                "bankMinor",
                "people",
                "assigned",
            ],
        );
        view["committedMinor"] = json!(committed);
        view["neededMinor"] = json!(need);
        view["ready"] = json!(ready);
        view["services"] = json!(services);
        // The clock itself is excluded. Crossing a deadline, switching a recipient
        // or changing a balance invalidates the stamp, even on a second device.
        let raw = fields(
            &d,
            &[
                "uid", "plan", "book", "decision", "changes", "serial", "tenant",
            ],
        );
        view["witness"] = json!(sha256_hex(
            &json!([
                view,
                raw,
                items,
                orders.iter().map(|o| &o["tariff"]).collect::<Vec<_>>()
            ])
            .to_string()
        ));
        view["now"] = json!(now);
        view["ok"] = json!(true);
        Ok(Self { raw, view, items })
    }
    fn prepare(&self, q: &Value) -> Check<Value> {
        if !validate(q) {
            return Err(INVALID);
        }
        if self.view["witness"] != q["witness"] {
            return Err(CHANGED);
        }
        if self.view["phase"] != "planned" || self.view["currency"] != "USD" {
            return Err(BLOCKED);
        }
        let mut data = self.raw.clone();
        match t(q, "action") {
            "limit" => {
                if n(q, "limitMinor") > n(&self.view, "budgetMinor")
                    || n(q, "limitMinor") < n(&self.view, "committedMinor")
                {
                    return Err("FULFILLMENT_LIMIT");
                }
                data["limitMinor"] = q["limitMinor"].clone()
            }
            "approve" => {
                let item = self
                    .items
                    .iter()
                    .find(|v| {
                        v["id"] == q["orderID"] && matches!(t(v, "issue"), "price" | "cancellation")
                    })
                    .ok_or(BLOCKED)?;
                data["orders"] = json!([item]);
                data["orderID"] = q["orderID"].clone();
                data["token"] = item["token"].clone()
            }
            "run" => {
                let list = self
                    .items
                    .iter()
                    .filter(|v| v["issue"] == "eligible")
                    .collect::<Vec<_>>();
                if list.is_empty() {
                    return Err(BLOCKED);
                }
                data["orders"] = json!(list);
            }
            _ => return Err(INVALID),
        }
        Ok(data)
    }
}
