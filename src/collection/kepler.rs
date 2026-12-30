//! Private Payments 21 client. Only server-issued, tenant-bound credentials
//! and immutable sale data can reach this module. A checkout is not a receipt.
use crate::active_sale_payment_projection::{date, matches_contract, t, uuid};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

type Check<T> = Result<T, &'static str>;
const CONFIG: &str = "PAYMENT_SANDBOX_NOT_CONFIGURED";
const QUOTE: &str = "APPROVED_QUOTE_REQUIRED";
const BAD: &str = "PAYMENT_EVIDENCE_MISMATCH";
const UNKNOWN: &str = "PAYMENT_RESULT_UNKNOWN";
const STATE: &str = "PAYMENT_CHECK_REQUIRED";
const MAX_RECEIPTS: usize = 24;

#[cfg(target_arch = "wasm32")]
mod transport;
#[cfg(target_arch = "wasm32")]
pub(crate) use transport::{call, config, context};
#[cfg(target_arch = "wasm32")]
mod checkout;
#[cfg(target_arch = "wasm32")]
pub(super) use checkout::{advance, pin, prepare, refresh, start};

fn ensure(valid: bool) -> Check<()> {
    if valid {
        Ok(())
    } else {
        Err(BAD)
    }
}
fn opaque(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}
fn positive_id<'a>(v: &'a Value, field: &str) -> Check<&'a str> {
    let x = t(v, field);
    ensure(uuid(x))?;
    Ok(x)
}
fn minor(v: &Value, k: &str) -> Check<i64> {
    let x = t(v, k);
    ensure(
        !x.is_empty()
            && x.len() <= 12
            && (x == "0" || !x.starts_with('0'))
            && x.bytes().all(|b| b.is_ascii_digit()),
    )?;
    x.parse().map_err(|_| BAD)
}
fn money(n: i64) -> Value {
    json!({"currency":"USD","amount_minor":n.to_string()})
}
fn amount(data: &Value) -> Check<i64> {
    data["amountMinor"]
        .as_i64()
        .filter(|x| (50..=1_000_000).contains(x))
        .ok_or(BAD)
}
fn checked_config(c: &Value, row: &Value) -> Check<()> {
    let host = t(c, "host");
    let valid = c["mode"] == "sandbox-v1"
        && c["org"] == row["org"]
        && opaque(t(c, "org"))
        && matches!(
            host,
            "payments-staging.iumrah.app"
                | "payments-sandbox.iumrah.app"
                | "payments-staging.iumrah.uz"
                | "payments-sandbox.iumrah.uz"
        )
        && ["tenant", "route_id", "account_id"]
            .iter()
            .all(|k| uuid(t(c, k)))
        && t(c, "country").len() == 2
        && t(c, "country").bytes().all(|b| b.is_ascii_uppercase())
        && c.get("max_risk_bps")
            .is_none_or(|n| n.as_u64().is_some_and(|v| v <= 10_000));
    if !valid {
        return Err(CONFIG);
    }
    let d = &row["data"];
    if !d.is_null() {
        ensure(
            d["tenant"] == c["tenant"]
                && d["host"] == c["host"]
                && d["routeID"] == c["route_id"]
                && d["accountID"] == c["account_id"]
                && d["country"] == c["country"]
                && d["contract"]["booking_id"] == t(row, "id").to_ascii_lowercase()
                && d["contract"]["agency_id"] == row["org"]
                && uuid(t(&d["contract"], "booking_id")),
        )?;
    }
    Ok(())
}

// One full Travel installment. External receipts are applied to this exact
// schedule before issuing the residual attempt. No counterparty, amount or
// ledger account is accepted from the mobile request.
fn build_pin(c: &Value, r: &Value, mut next_id: impl FnMut() -> Option<String>) -> Check<Value> {
    checked_config(c, r)?;
    let sale = t(r, "id").to_ascii_lowercase();
    let party = r["party"]
        .as_i64()
        .filter(|x| (1..=10_000).contains(x))
        .ok_or(QUOTE)?;
    let total = r["total"]
        .as_i64()
        .filter(|x| (1..=500_000_000).contains(x))
        .ok_or(QUOTE)?;
    let group = t(r, "group_id");
    let q = &c["quotes"][group];
    let price = format!("{}:{}", group, r["group_revision"].as_i64().ok_or(QUOTE)?);
    if !uuid(&sale)
        || !opaque(group)
        || !opaque(&price)
        || q["revision"] != r["group_revision"]
        || r["unit_minor"].as_i64().and_then(|n| n.checked_mul(party)) != Some(total)
        || !uuid(t(q, "collection_account_id"))
        || q["collection_account_id"] == c["account_id"]
    {
        return Err(QUOTE);
    }
    let mut codes = BTreeSet::new();
    let mut accounts = BTreeSet::from([t(q, "collection_account_id"), t(c, "account_id")]);
    let mut components = Vec::new();
    let mut shares = Vec::new();
    let mut sum = 0i64;
    for line in q["components"]
        .as_array()
        .filter(|v| (2..=32).contains(&v.len()))
        .ok_or(QUOTE)?
    {
        let service = t(line, "service_kind");
        let kind = match service {
            "hotel" | "flight" | "guide" | "visa" | "esim" | "insurance" | "transfer" | "other" => {
                "supplier"
            }
            "operator_commission" | "platform_margin" | "processor_fee" | "refund_reserve" => {
                service
            }
            _ => return Err(QUOTE),
        };
        let reference = t(line, "reference_id");
        let account = t(line, "payable_account_id");
        if !uuid(reference)
            || !codes.insert(reference)
            || !uuid(account)
            || !accounts.insert(account)
        {
            return Err(QUOTE);
        }
        let n = line["unit_minor"]
            .as_i64()
            .and_then(|u| u.checked_mul(party))
            .filter(|u| *u > 0 && *u <= total)
            .ok_or(QUOTE)?;
        sum = sum.checked_add(n).ok_or(QUOTE)?;
        let (partner, due) = if matches!(kind, "platform_margin" | "refund_reserve") {
            (Value::Null, Value::Null)
        } else {
            if !uuid(t(line, "partner_id")) {
                return Err(QUOTE);
            }
            (
                line["partner_id"].clone(),
                json!(date(t(line, "due_at")).ok_or(QUOTE)?),
            )
        };
        let id = next_id().ok_or(UNKNOWN)?;
        shares.push(json!({"component_id":id,"amount_minor":n.to_string()}));
        components.push(json!({"service_kind":service,"external_ref":reference,
            "service_units":if kind=="supplier"{party}else{0},
            "definition":{"id":id,"reference_id":reference,"kind":kind,"partner_id":partner,
            "payable_account_id":account,"due_at":due,"rule":{"kind":"fixed","amount_minor":n.to_string()}}}));
    }
    if sum != total
        || !components
            .iter()
            .any(|x| x["definition"]["kind"] == "supplier")
    {
        return Err(QUOTE);
    }
    let due = date(t(q, "final_due_at")).ok_or(QUOTE)?;
    let schedule = next_id().ok_or(UNKNOWN)?;
    let contract = json!({"booking_id":sale,"booking_ref":sale,"package_id":group,"agency_id":r["org"],
        "group_id":group,"price_ref":price,"kind":if party==1{"individual"}else{"group"},
        "traveler_count":party,"money":money(total),"collection_account_id":q["collection_account_id"],
        "components":components,"installments":[{"id":schedule,"kind":"full","due_at":due,"shares":shares}]});
    let mut external = Vec::new();
    let mut ids = BTreeSet::new();
    let mut paid = 0i64;
    for entry in r["receipts"]
        .as_array()
        .filter(|x| x.len() <= MAX_RECEIPTS)
        .ok_or(STATE)?
    {
        let channel = match t(entry, "kind") {
            "collect" => "cash",
            "bankReceipt" => "external_bank",
            // A historic cash refund requires the specific original, approved
            // Travel reduction and eligible shares. Never silently net it.
            _ => return Err(STATE),
        };
        let eid = t(entry, "id").to_ascii_lowercase();
        ensure(uuid(&eid) && ids.insert(eid.clone()))?;
        let n = entry["amountMinor"]
            .as_i64()
            .filter(|x| *x > 0 && *x < total)
            .ok_or(BAD)?;
        paid += n;
        external.push(json!({"kind":"receipt","channel":channel,"money":money(n),
            "evidence_ref":format!("business:{sale}:{eid}"),"original_receipt_id":null}));
    }
    ensure(r["paid"] == paid)?;
    if !(50..=1_000_000).contains(&(total - paid)) {
        return Err("PAYMENT_AMOUNT_UNSUPPORTED");
    }
    Ok(
        json!({"tenant":c["tenant"],"host":c["host"],"country":c["country"],"routeID":c["route_id"],
        "accountID":c["account_id"],"riskBps":c.get("max_risk_bps").and_then(Value::as_u64).unwrap_or(0),
        "contract":contract,"external":external}),
    )
}

fn checkout_request(d: &Value, intent: &str) -> Value {
    json!({"intent_id":intent,"country":d["country"],"require_partial_capture":false,"max_risk_bps":d["riskBps"]})
}
fn checked_attempt(d: &Value, attempt: &Value) -> Check<()> {
    let contract = &d["contract"];
    let installment = &contract["installments"][0];
    let plan = &attempt["settlement_plan"];
    let expected = amount(d)?;
    positive_id(attempt, "id")?;
    positive_id(attempt, "intent_id")?;
    ensure(
        attempt["booking_id"] == contract["booking_id"]
            && attempt["installment_id"] == installment["id"]
            && attempt["money"] == money(expected)
            && plan["collection_account_id"] == contract["collection_account_id"],
    )?;
    let mut budgets = BTreeMap::new();
    for x in contract["components"].as_array().ok_or(BAD)? {
        let def = &x["definition"];
        ensure(budgets.insert(positive_id(def, "id")?, def).is_none())?;
    }
    let mut shares = BTreeMap::new();
    let mut sum = 0i64;
    for share in attempt["shares"].as_array().ok_or(BAD)? {
        let id = positive_id(share, "component_id")?;
        let n = minor(share, "amount_minor")?;
        ensure(
            shares.insert(id, n).is_none()
                && n <= minor(&budgets.get(id).ok_or(BAD)?["rule"], "amount_minor")?,
        )?;
        sum = sum.checked_add(n).ok_or(BAD)?;
    }
    ensure(sum == expected && shares.len() == budgets.len())?;
    for def in plan["components"].as_array().ok_or(BAD)? {
        let id = positive_id(def, "id")?;
        let mut original = (*budgets.remove(id).ok_or(BAD)?).clone();
        original["rule"]["amount_minor"] = json!(shares[id].to_string());
        ensure(original == *def)?;
    }
    ensure(budgets.is_empty())
}

fn check_plan(d: &Value, a: &Value, plan: &Value) -> Check<()> {
    positive_id(plan, "id")?;
    ensure(
        plan["intent_id"] == a["intent_id"]
            && plan["booking_id"] == a["booking_id"]
            && plan["money"] == money(amount(d)?)
            && plan["collection_account_id"] == d["contract"]["collection_account_id"],
    )?;
    let actual = plan["components"].as_array().ok_or(BAD)?;
    let expected = a["settlement_plan"]["components"].as_array().ok_or(BAD)?;
    ensure(
        actual.len() == expected.len()
            && actual.iter().zip(expected).all(|(x, e)| {
                x["definition"] == *e && x["initial_budget_minor"] == e["rule"]["amount_minor"]
            }),
    )
}

// Reject impossible transitions and stale reads even when HTTP returned 200.
fn validate_lifecycle(d: &Value, s: &Value) -> Check<()> {
    let n = amount(d)?;
    let rev = s["revision"].as_i64().ok_or(BAD)?;
    ensure(
        s["intent_id"] == positive_id(d, "intent")?
            && s["money"] == money(n)
            && rev >= d["lifecycleRevision"].as_i64().unwrap_or(0),
    )?;
    let auth = minor(s, "authorized_minor")?;
    let captured = minor(s, "captured_minor")?;
    let released = minor(s, "released_minor")?;
    ensure(auth <= n && captured + released <= auth)?;
    let op = &s["last_operation"];
    let status = t(s, "status");
    if status == "draft" {
        return ensure(
            rev == 0 && op.is_null() && auth == 0 && s["authorization_provider_id"].is_null(),
        );
    }
    let id = positive_id(op, "id")?;
    let kind = t(op, "kind");
    let phase = t(op, "phase");
    ensure(rev > 0 && matches!(kind, "authorize" | "capture" | "cancel"))?;
    if !op["provider_route"].is_null() {
        ensure(op["provider_route"] == d["routeID"])?;
    }
    if !op["provider_operation_id"].is_null() {
        ensure(opaque(t(op, "provider_operation_id")))?;
    }
    if kind == "authorize" && !d["authorizationOperationID"].is_null() {
        ensure(d["authorizationOperationID"] == id)?
    }
    if auth > 0 {
        ensure(opaque(t(s, "authorization_provider_id")))?;
    }
    if kind != "cancel" {
        ensure(op["money"] == money(n))?;
    }
    ensure(match status {
        "awaiting_authorization" => {
            kind == "authorize" && matches!(phase, "queued" | "in_flight") && auth == 0
        }
        "authorized" => {
            auth == n
                && captured == 0
                && released == 0
                && ((kind == "authorize"
                    && phase == "succeeded"
                    && op["provider_route"] == d["routeID"]
                    && op["provider_operation_id"] == s["authorization_provider_id"])
                    || (kind != "authorize" && phase == "failed"))
        }
        "declined" | "expired" => kind == "authorize" && phase == "failed" && auth == 0,
        "canceled" => kind == "cancel" && phase == "succeeded" && released == auth && captured == 0,
        "capture_pending" => {
            kind == "capture"
                && matches!(phase, "queued" | "in_flight")
                && auth == n
                && captured == 0
        }
        "cancel_pending" => {
            kind == "cancel" && matches!(phase, "queued" | "in_flight") && captured == 0
        }
        "captured" => {
            kind == "capture"
                && phase == "succeeded"
                && captured == n
                && op["provider_route"] == d["routeID"]
                && opaque(t(op, "provider_operation_id"))
        }
        "requires_action" => phase == "requires_action" && captured == 0,
        "unknown" => phase == "unknown" && captured == 0,
        // Partial captures are not supported by the configured sandbox route.
        _ => false,
    })
}
fn checked_capture<'a>(d: &Value, s: &Value, p: &'a Value) -> Check<&'a Value> {
    validate_lifecycle(d, s)?;
    ensure(
        s["status"] == "captured"
            && p["intent_id"] == d["intent"]
            && p["plan_id"] == positive_id(d, "plan")?
            && p["currency"] == "USD"
            && p.get("next_after") == Some(&Value::Null)
            && p["entries"].as_array().is_some_and(|x| x.len() == 1),
    )?;
    let event = &p["entries"][0];
    positive_id(event, "capture_event_id")?;
    ensure(
        event["sequence"].as_i64().is_some_and(|x| x > 0)
            && event["operation_id"] == s["last_operation"]["id"]
            && event["money"] == s["money"]
            && match t(event, "allocation") {
                "allocated" => uuid(t(event, "funding_id")) && uuid(t(event, "journal_id")),
                "unallocated" => {
                    event.get("funding_id") == Some(&Value::Null)
                        && event.get("journal_id") == Some(&Value::Null)
                }
                _ => false,
            },
    )?;
    Ok(event)
}

#[derive(Default)]
struct Cases {
    voluntary: i64,
    disputed: i64,
    refund_open: bool,
    dispute_open: bool,
    items: Vec<Value>,
}

fn check_cases(d: &Value, s: &Value, rows: &[Value]) -> Check<Cases> {
    let mut out = Cases::default();
    let mut ids = BTreeSet::new();
    for v in rows {
        let c = &v["case"];
        let id = positive_id(c, "id")?;
        let req = &c["request"];
        let n = minor(&req["money"], "amount_minor")?;
        let revision = v["revision"].as_i64().ok_or(BAD)?;
        ensure(
            s["status"] == "captured"
                && ids.insert(id)
                && c["plan_id"] == d["plan"]
                && c["route_id"] == d["routeID"]
                && c["payment_ref"] == s["authorization_provider_id"]
                && req["intent_id"] == d["intent"]
                && revision >= 0
                && req["money"] == money(n)
                && n > 0
                && n <= amount(d)?,
        )?;
        let status = t(v, "status");
        let kind = t(c, "kind");
        match (kind, status) {
            ("refund", "succeeded") => out.voluntary += n,
            ("refund", "requested" | "approved" | "claimed" | "unknown" | "pending") => {
                out.refund_open = true
            }
            ("dispute", "opened") => out.dispute_open = true,
            ("dispute", "debited" | "lost") => {
                out.disputed += n;
                out.dispute_open = true;
            }
            ("refund", "failed" | "canceled") | ("dispute", "won" | "recovered") => {}
            _ => return Err(BAD),
        }
        out.items
            .push(json!({"id":id,"kind":kind,"status":status,"amountMinor":n,"revision":revision}));
    }
    ensure(out.voluntary + out.disputed <= amount(d)?)?;
    for old in d["returns"].as_array().into_iter().flatten() {
        let current = out.items.iter().find(|i| i["id"] == old["id"]).ok_or(BAD)?;
        ensure(
            current["kind"] == old["kind"]
                && current["amountMinor"] == old["amountMinor"]
                && (current == old
                    || current["revision"].as_i64().ok_or(BAD)?
                        > old["revision"].as_i64().ok_or(BAD)?),
        )?;
    }
    Ok(out)
}

fn optional_minor(v: &Value, k: &str) -> Check<i64> {
    if v.get(k).is_none() {
        Ok(0)
    } else {
        minor(v, k)
    }
}

// One attempt, one currency, one schedule. Each component must independently
// reconcile. Never subtract a surplus on one component from another's debt.
fn project(
    d: &Value,
    s: &Value,
    v: &Value,
    summary: &Value,
    rows: &[Value],
    funding: &Value,
) -> Check<Value> {
    validate_lifecycle(d, s)?;
    let contract = &d["contract"];
    let orig = minor(&contract["money"], "amount_minor")?;
    let schedule = &contract["installments"][0];
    let n = amount(d)?;
    let gross = minor(s, "captured_minor")?;
    let cases = check_cases(d, s, rows)?;
    let state = t(s, "status");
    let terminal = matches!(state, "captured" | "declined" | "expired" | "canceled");
    let booking = positive_id(contract, "booking_id")?;
    ensure(
        v["contract"]["id"] == booking
            && matches_contract(contract, &v["contract"]["request"])
            && v["installments"].as_array().is_some_and(|a| a.len() == 1),
    )?;
    let inst = &v["installments"][0];
    ensure(
        inst["installment_id"] == schedule["id"]
            && minor(inst, "unallocated_minor")? == 0
            && minor(inst, "confirmed_captured_minor")? == gross
            && inst.get("active_intent_id").is_some()
            && if terminal {
                inst["active_intent_id"].is_null()
            } else {
                inst["active_intent_id"] == d["intent"]
            },
    )?;
    let mut budgets = BTreeMap::new();
    for x in schedule["shares"].as_array().ok_or(BAD)? {
        ensure(
            budgets
                .insert(positive_id(x, "component_id")?, minor(x, "amount_minor")?)
                .is_none(),
        )?;
    }
    let mut allocated = BTreeMap::new();
    if gross > 0 {
        ensure(funding["plan_id"] == d["plan"] && funding["money"] == money(gross))?;
        for share in funding["shares"].as_array().ok_or(BAD)? {
            let id = positive_id(share, "component_id")?;
            ensure(
                budgets.contains_key(id)
                    && allocated
                        .insert(id, minor(share, "amount_minor")?)
                        .is_none(),
            )?;
        }
    } else {
        ensure(funding.is_null())?;
    }
    let (mut cash, mut bank) = (0i64, 0i64);
    let ext = d["external"].as_array().ok_or(BAD)?;
    for e in ext {
        let x = minor(&e["money"], "amount_minor")?;
        ensure(e["money"] == money(x) && e["kind"] == "receipt")?;
        match t(e, "channel") {
            "cash" => cash += x,
            "external_bank" => bank += x,
            _ => return Err(BAD),
        }
    }
    ensure(orig == n + cash + bank)?;
    let (mut total, mut received, mut charged, mut refunded, mut due, mut credit) =
        (0i64, 0i64, 0i64, 0i64, 0i64, 0i64);
    for x in v["positions"].as_array().ok_or(BAD)? {
        let cid = positive_id(x, "component_id")?;
        let start = budgets.remove(cid).ok_or(BAD)?;
        let reduced = minor(x, "reduced_minor")?;
        let paid = minor(x, "captured_allocated_minor")?;
        let returned = optional_minor(x, "refunded_minor")?;
        let offline = optional_minor(x, "external_received_minor")?;
        let balance = start - reduced - paid + returned - offline;
        ensure(
            x["installment_id"] == schedule["id"]
                && minor(x, "original_minor")? == start
                && paid == allocated.remove(cid).unwrap_or(0)
                && reduced <= start
                && returned <= paid
                && optional_minor(x, "external_corrected_minor")? == 0
                && optional_minor(x, "external_refunded_minor")? == 0
                && minor(x, "due_minor")? == balance.max(0)
                && minor(x, "credit_required_minor")? == (-balance).max(0),
        )?;
        total += start - reduced;
        received += offline;
        charged += paid;
        refunded += returned;
        due += balance.max(0);
        credit += (-balance).max(0);
    }
    ensure(
        budgets.is_empty()
            && allocated.is_empty()
            && received == cash + bank
            && charged == gross
            && refunded == cases.voluntary,
    )?;
    let blocked = cases.refund_open || cases.dispute_open;
    let expected = if !terminal || blocked {
        "review"
    } else if credit > 0 {
        "refund_due"
    } else if total == 0 {
        "nothing_due"
    } else if due == 0 {
        "paid"
    } else if received + charged > refunded {
        "partial"
    } else {
        "unpaid"
    };
    ensure(
        summary["booking_id"] == booking
            && summary["currency"] == "USD"
            && summary["revision"] == ext.len()
            && summary["status"] == expected
            && summary["returns_blocked"] == blocked
            && summary["active_attempts"] == if terminal { 0 } else { 1 }
            && minor(summary, "total_minor")? == total
            && minor(summary, "cash_minor")? == cash
            && minor(summary, "external_bank_minor")? == bank
            && minor(summary, "online_minor")? == charged - refunded
            && minor(summary, "unallocated_minor")? == 0
            && minor(summary, "due_minor")? == due
            && minor(summary, "credit_required_minor")? == credit,
    )?;
    let status = if cases.dispute_open {
        "dispute"
    } else if cases.refund_open || credit > 0 {
        "refundPending"
    } else if refunded > 0 {
        "refunded"
    } else if gross == n && due == 0 {
        if d["onlineMinor"].as_i64().unwrap_or(0) >= n {
            "settled"
        } else {
            "captured"
        }
    } else if state == "draft" {
        "open"
    } else if terminal && gross == 0 {
        "failed"
    } else {
        "review"
    };
    let op = &s["last_operation"];
    let mut out = json!({"status":status,"lifecycleRevision":s["revision"],"lifecycleStatus":state,
        "operationID":op["id"],"providerOperationID":op["provider_operation_id"],"capturedMinor":gross,
        "returnedMinor":refunded+cases.disputed,"voluntaryMinor":refunded,"disputedMinor":cases.disputed,
        "reducedMinor":orig-total,"dueMinor":due,"creditMinor":credit,"returns":cases.items});
    if op["kind"] == "authorize" {
        out["authorizationOperationID"] = op["id"].clone();
    }
    if gross > 0 {
        out["fundingID"] = funding["id"].clone();
        out["journalID"] = funding["journal_id"].clone();
        out["captureEventID"] = funding["capture_event_id"].clone();
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
