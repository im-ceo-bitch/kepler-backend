//! Master 08. The counter receives only a view. A receipt requires two
//! independent facts: a captured Travel attempt and a matched bank line.
use crate::active_sale_payment_projection::{t, uuid};
use serde_json::{json, Value};
#[cfg(target_arch = "wasm32")]
mod http;
mod kepler;
#[cfg(target_arch = "wasm32")]
pub(crate) use kepler::{call as kepler_call, context as kepler_context};
mod statement;
#[cfg(target_arch = "wasm32")]
pub use http::{dispatch, public};

fn n(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or(-1)
}
fn merge(d: &mut Value, fields: Value) {
    if let (Some(target), Value::Object(src)) = (d.as_object_mut(), fields) {
        target.extend(src)
    }
}
fn valid_request(q: &Value) -> bool {
    let id = t(q, "id").to_ascii_lowercase();
    let op = t(q, "action");
    let keys = match op {
        "create" if n(q, "amountMinor") > 0 && q["revision"] == 0 => 4,
        "refresh" | "renew" | "capture" => 3,
        "reconcile" if uuid(&t(q, "statementID").to_ascii_lowercase()) => 4,
        _ => return false,
    };
    uuid(&id) && n(q, "revision") >= 0 && q.as_object().is_some_and(|m| m.len() == keys)
}
fn actions(row: &Value, enabled: bool, started: bool) -> Vec<&'static str> {
    let d = &row["data"];
    let mut ops = Vec::new();
    if !enabled || row["phase"] == "closed" || row["legacy"] == 1 {
        return ops;
    }
    if d.is_null() {
        if row["canCreate"] == 1 {
            ops.push("create")
        }
        return ops;
    }
    if row["canRefresh"] != 1 || d["status"] == "failed" {
        return ops;
    }
    ops.push("refresh");
    if d["status"] == "open" && !started && n(d, "expiresAt") <= n(row, "now") {
        ops.push("renew")
    }
    if row["owner"] == 1 {
        if d["lifecycleStatus"] == "authorized"
            && d["status"] == "review"
            && started
            && d["captureAttempt"] != true
        {
            ops.push("capture");
        }
        if statement::movement(d).is_some() {
            ops.push("reconcile")
        }
    }
    ops
}
fn view(row: &Value, enabled: bool, started: bool, link: Option<String>) -> Value {
    let d = &row["data"];
    let mut issue = if row["legacy"] == 1 {
        "LEGACY"
    } else if row["phase"] == "closed" {
        "CLOSED"
    } else if !enabled {
        "DISABLED"
    } else if !row["request_id"].is_null() && row["requested"] != n(row, "total") - n(row, "paid") {
        "CASH_MISMATCH"
    } else {
        t(d, "issue")
    };
    let mut item = Value::Null;
    if !d.is_null() {
        let mut state = t(d, "status");
        if started && state == "open" {
            state = "review";
            issue = "CHECK_REQUIRED";
        }
        let url = if enabled
            && state == "open"
            && n(d, "expiresAt") > n(row, "now")
            && row["canRefresh"] == 1
            && row["phase"] != "closed"
        {
            link
        } else {
            None
        };
        let cases:Vec<_>=d["returns"].as_array().into_iter().flatten().map(|r|
     json!({"id":r["id"],"kind":r["kind"],"status":r["status"],"revision":r["revision"],"amountMinor":r["amountMinor"]})).collect();
        item = json!({"id":d["id"],"status":state,"amountMinor":d["amountMinor"],"onlineMinor":d["onlineMinor"],
     "refundedMinor":d["refundedMinor"],"capturedMinor":n(d,"capturedMinor").max(0),"disputedMinor":n(d,"disputedMinor").max(0),
     "updated":d["updated"],"expires":d["expiresAt"],"url":url,"returns":cases});
    }
    json!({"ok":true,"org":row["org"],"uid":row["uid"],"now":row["now"],"saleID":row["id"],
 "revision":n(d,"revision").max(0),"enabled":enabled,"sandbox":true,"owner":row["owner"]==1,
 "totalMinor":row["total"],"paidMinor":row["paid"],"reductionMinor":n(row,"reductionMinor").max(0),"dueMinor":n(row,"total")-n(row,"paid")-n(row,"reductionMinor").max(0),
 "allowed":actions(row,enabled,started),"item":item,"issue":(!issue.is_empty()).then_some(issue)})
}
#[cfg(test)]
mod tests;
