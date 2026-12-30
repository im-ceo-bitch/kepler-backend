//! Isolated Payments 21 Treasury provider. The cashier cannot supply a
//! beneficiary address, API endpoint, settlement or fee schedule.
use crate::active_sale_payment_projection::{t, uuid};
use serde_json::{json, Value};
use std::collections::BTreeSet;
type Check<T> = Result<T, &'static str>;
const CONFIG: &str = "PAYOUT_NOT_CONFIGURED";
const BAD: &str = "PAYOUT_EVIDENCE_MISMATCH";
const MAX: i64 = 9_007_199_254_740_991;
#[cfg(target_arch = "wasm32")]
mod http;
#[cfg(target_arch = "wasm32")]
pub(super) use http::{available, pin, reserve, tenant, verify};
fn ensure(valid: bool) -> Check<()> {
    if valid {
        Ok(())
    } else {
        Err(BAD)
    }
}
fn reference(x: &str, limit: usize) -> bool {
    (1..=limit).contains(&x.len())
        && x.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}
fn price(v: &Value, k: &str, limit: i64) -> Check<i64> {
    v[k].as_i64()
        .filter(|n| (0..=limit).contains(n))
        .ok_or(CONFIG)
}
fn config<'a>(all: &'a Value, org: &str) -> Check<&'a Value> {
    let c = if all.get("organizations").is_some() {
        &all["organizations"][org]
    } else {
        all
    };
    let mut keys = BTreeSet::new();
    if !reference(org, 128)
        || c["org"] != org
        || c["mode"] != "sandbox-v1"
        || !matches!(
            t(c, "host"),
            "payments-staging.iumrah.app"
                | "payments-sandbox.iumrah.app"
                | "payments-staging.iumrah.uz"
                | "payments-sandbox.iumrah.uz"
        )
        || !uuid(t(c, "tenant"))
        || !uuid(t(c, "account_id"))
        || !reference(t(c, "evidence_source"), 64)
        || ![
            "settlement_token",
            "auditor_token",
            "access_id",
            "access_secret",
        ]
        .iter()
        .all(|k| {
            let value = t(c, k);
            (1..=512).contains(&value.len())
                && value.bytes().all(|b| (33..=126).contains(&b))
                && keys.insert(value)
        })
    {
        return Err(CONFIG);
    }
    Ok(c)
}
fn offer(c: &Value, supplier: &str, currency: &str) -> Check<Value> {
    let v = &c["suppliers"][supplier];
    let recipient = t(v, "supplier_ref");
    if !reference(supplier, 128)
        || c["org"] == supplier
        || !reference(recipient, 80)
        || currency != "USD"
        || v["currency"] != currency
        || v["enabled"] != true
        || c["suppliers"]
            .as_object()
            .ok_or(CONFIG)?
            .values()
            .filter(|item| item["supplier_ref"] == recipient)
            .count()
            != 1
    {
        return Err(CONFIG);
    }
    Ok(
        json!({"recipient":recipient,"feeBps":price(v,"fee_bps",10000)?,"fixMinor":price(v,"fix_minor",MAX)?}),
    )
}
fn fee(q: &Value, amount: i64) -> Check<i64> {
    ensure((1..=MAX).contains(&amount))?;
    let bps = price(q, "feeBps", 10000)?;
    let fix = price(q, "fixMinor", MAX)?;
    let f = (i128::from(amount) * i128::from(bps) + 9999) / 10000 + i128::from(fix);
    ensure(f <= i128::from(MAX - amount))?;
    Ok(f as i64)
}
fn make_pin(
    c: &Value,
    supplier: &str,
    currency: &str,
    id: &str,
    amount: i64,
    charge: i64,
    due: &str,
) -> Check<Value> {
    let q = offer(c, supplier, currency)?;
    ensure(uuid(id))?;
    if fee(&q, amount)? != charge {
        return Err("PAYOUT_FEE_CHANGED");
    }
    Ok(
        json!({"id":id,"org":c["org"],"supplier":supplier,"tenant":c["tenant"],"host":c["host"],
        "accountID":c["account_id"],"supplierRef":q["recipient"],"recipient":q["recipient"],"source":c["evidence_source"],
        "currency":currency,"amountMinor":amount,"feeMinor":charge,"feeBps":q["feeBps"],"fixMinor":q["fixMinor"],"dueOn":due}),
    )
}
fn check_pin(c: &Value, p: &Value) -> Check<()> {
    let supplier = t(p, "supplier");
    // Do not reprice an existing commitment on a later tariff change.
    ensure(
        c["org"] == p["org"]
            && c["tenant"] == p["tenant"]
            && c["host"] == p["host"]
            && c["account_id"] == p["accountID"]
            && c["evidence_source"] == p["source"]
            && uuid(t(p, "id"))
            && p["supplierRef"] == p["recipient"]
            && offer(c, supplier, t(p, "currency"))?["recipient"] == p["supplierRef"]
            && p["feeMinor"] == fee(p, p["amountMinor"].as_i64().ok_or(BAD)?)?,
    )
}
fn money(n: i64) -> Value {
    json!({"currency":"USD","amount_minor":n.to_string()})
}
fn principal(p: &Value) -> Check<Value> {
    Ok(money(
        p["amountMinor"]
            .as_i64()
            .filter(|n| (1..=MAX).contains(n))
            .ok_or(BAD)?,
    ))
}
fn obligation(p: &Value) -> Check<Value> {
    let id = t(p, "id");
    Ok(
        json!({"kind":"obligate","account_id":p["accountID"],"invoice_ref":format!("iu9.pay.{id}"),
        "departure_ref":id,"supplier_ref":p["supplierRef"],"terms_ref":format!("iu9.terms.{id}"),
        "route":"iumrah","money":principal(p)?,"due_on":p["dueOn"]}),
    )
}
fn hold(p: &Value, obligation: &str) -> Check<Value> {
    ensure(uuid(obligation))?;
    Ok(json!({"kind":"reserve","obligation_id":obligation,"money":principal(p)?}))
}
fn event<'a>(v: &'a Value, cmd: &Value) -> Check<&'a str> {
    let audit = &v["audit"];
    ensure(
        uuid(t(v, "id"))
            && v["revision"].as_i64().is_some_and(|n| n > 0)
            && v["command"] == *cmd
            && ["actor_id", "request_id", "correlation_id"]
                .iter()
                .all(|k| uuid(t(audit, k)))
            && !t(audit, "created_at").is_empty(),
    )?;
    Ok(t(v, "id"))
}
fn confirmed(p: &Value, bill: &Value, held: &Value) -> Check<()> {
    let b = &bill["obligation"];
    let r = &held["reservation"];
    let oid = event(b, &obligation(p)?)?;
    ensure(
        oid == p["obligationID"]
            && oid != p["reservationID"]
            && held["status"] == "confirmed"
            && event(r, &hold(p, oid)?)? == p["reservationID"]
            && b["revision"].as_i64() < r["revision"].as_i64()
            && bill["paid_minor"] == principal(p)?["amount_minor"]
            && [
                "reserved_minor",
                "unknown_minor",
                "canceled_minor",
                "outstanding_minor",
                "unreserved_minor",
            ]
            .iter()
            .all(|k| bill[*k] == "0"),
    )
}

fn once<'a>(list: &'a Value, key: &str) -> Check<&'a Value> {
    let mut items = list
        .as_array()
        .ok_or(BAD)?
        .iter()
        .filter(|x| x["evidence_ref"] == key);
    let item = items.next().ok_or(BAD)?;
    ensure(items.next().is_none())?;
    Ok(item)
}
fn matched<'a>(v: &'a Value, key: &str, direction: &str, n: i64, target: Value) -> Check<&'a str> {
    let bank = once(&v["statement"]["input"]["lines"], key)?;
    let row = once(&v["rows"], key)?;
    let action = &row["action"];
    ensure(
        row["status"] == "matched"
            && row["bank"] == *bank
            && row["internal"] == *bank
            && bank["direction"] == direction
            && bank["money"] == money(n)
            && bank.get("target") == Some(&target)
            && !t(bank, "occurred_at").is_empty()
            && (action.is_null()
                || (action["statement_id"] == v["statement"]["id"]
                    && action["command"] == json!({"kind":"apply","evidence_ref":key})
                    && uuid(t(action, "posting_id")))),
    )?;
    Ok(t(bank, "occurred_at"))
}
fn evidence(p: &Value, statement: &str, refund: Option<(&str, i64)>, v: &Value) -> Check<Value> {
    let s = &v["statement"];
    let input = &s["input"];
    let summary = &v["summary"];
    let digest = t(input, "source_sha256");
    ensure(
        uuid(statement)
            && uuid(t(p, "reservationID"))
            && s["id"] == statement
            && summary["statement_id"] == statement
            && s["revision"].as_i64().is_some_and(|n| n > 0)
            && s["revision"] == summary["revision"]
            && reference(t(input, "statement_ref"), 128)
            && summary["statement_ref"] == input["statement_ref"]
            && input["account_id"] == p["accountID"]
            && summary["account_id"] == p["accountID"]
            && input["evidence_source"] == p["source"]
            && summary["evidence_source"] == p["source"]
            && digest.len() == 64
            && digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && summary["blocking"] == 0
            && summary["mismatch"] == 0
            && summary["missing_bank"] == 0
            && summary["ready"] == 0
            && summary["matched"].as_u64()
                == Some(
                    v["rows"]
                        .as_array()
                        .ok_or(BAD)?
                        .iter()
                        .filter(|x| x["status"] == "matched")
                        .count() as u64,
                ),
    )?;
    let id = t(p, "id");
    let amount = price(p, "amountMinor", MAX)?;
    let charge = price(p, "feeMinor", MAX)?;
    let mut fee_ref = None;
    let (key, time) = if let Some((return_id, n)) = refund {
        ensure(uuid(return_id) && return_id != id && (1..=amount).contains(&n))?;
        // Treasury has no target for ordinary credits. The normalized
        // reference must identify BOTH the original payment and the return.
        let key = format!("iu9.r.{id}.{return_id}");
        let stamp = matched(v, &key, "credit", n, Value::Null)?;
        (key, stamp)
    } else {
        let key = format!("iu9.pay.{id}");
        let target = json!({"kind":"reservation","reservation_id":p["reservationID"],"supplier_ref":p["supplierRef"]});
        let stamp = matched(v, &key, "debit", amount, target)?;
        let cost = format!("iu9.fee.{id}");
        if charge > 0 {
            matched(v, &cost, "debit", charge, Value::Null)?;
            fee_ref = Some(cost);
        } else {
            for list in [&v["rows"], &input["lines"]] {
                ensure(
                    !list
                        .as_array()
                        .ok_or(BAD)?
                        .iter()
                        .any(|x| x["evidence_ref"] == cost),
                )?;
            }
        }
        (key, stamp)
    };
    Ok(
        json!({"bankRef":key,"statementID":statement,"feeRef":fee_ref,"source":p["source"],
       "sha256":digest,"occurredAt":time,"reservationID":p["reservationID"]}),
    )
}
#[cfg(test)]
mod tests;
