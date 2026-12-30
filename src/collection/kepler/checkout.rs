use super::*;
use worker::Env;

const TRAVEL: &str = "travel_operator";
const COLLECT: &str = "collection_recorder";
const SETTLE: &str = "settlement_operator";
const CHECKOUT: &str = "checkout_operator";
const PAYMENT: &str = "payment_operator";
const REFUND: &str = "refund_reader";

pub(crate) fn pin(env: &Env, row: &Value) -> Check<Value> {
    let c = config(env, row)?;
    let result = build_pin(&c, row, crate::active_sale_crypto::uuid)?;
    let due = unix(&result["contract"]["installments"][0]["due_at"])?;
    if due <= row["now"].as_i64().ok_or(BAD)? {
        return Err(QUOTE);
    }
    Ok(result)
}
fn unix(date: &Value) -> Check<i64> {
    chrono::DateTime::parse_from_rfc3339(date.as_str().ok_or(BAD)?)
        .map(|v| v.timestamp())
        .map_err(|_| BAD)
}
async fn post(c: &Value, role: &str, path: &str, payload: &Value, key: &str) -> Check<Value> {
    call(c, role, path, Some(payload), Some(key)).await
}
async fn get(c: &Value, role: &str, path: &str) -> Check<Value> {
    call(c, role, path, None, None).await
}

async fn issue(c: &Value, d: &Value) -> Check<Value> {
    let contract = &d["contract"];
    let booking = positive_id(contract, "booking_id")?;
    let ext = d["external"]
        .as_array()
        .filter(|a| a.len() <= MAX_RECEIPTS)
        .ok_or(BAD)?;
    context(c, TRAVEL).await?;
    context(c, SETTLE).await?;
    if !ext.is_empty() {
        context(c, COLLECT).await?;
    }
    let key = format!("business:{booking}");
    let proof = post(
        c,
        TRAVEL,
        "/v1/travel/contracts",
        contract,
        &format!("{key}:contract"),
    )
    .await?;
    ensure(proof["id"] == booking && matches_contract(contract, &proof["request"]))?;
    let prefix = format!("/v1/travel/bookings/{booking}");
    for (i, e) in ext.iter().enumerate() {
        let receipt = post(
            c,
            COLLECT,
            &format!("{prefix}/external-payments"),
            e,
            t(e, "evidence_ref"),
        )
        .await?;
        positive_id(&receipt, "id")?;
        ensure(
            receipt["booking_id"] == booking
                && receipt["request"] == *e
                && receipt["revision"] == i + 1,
        )?;
    }
    let req = json!({"installment_id":contract["installments"][0]["id"]});
    let a = post(
        c,
        TRAVEL,
        &format!("{prefix}/attempts"),
        &req,
        &format!("{key}:attempt"),
    )
    .await?;
    checked_attempt(d, &a)?;
    let intent = positive_id(&a, "intent_id")?;
    let p = post(
        c,
        SETTLE,
        &format!("/v1/payment-intents/{intent}/settlement-plan"),
        &a["settlement_plan"],
        &format!("{key}:plan"),
    )
    .await?;
    check_plan(d, &a, &p)?;
    Ok(json!({"intent":intent,"plan":p["id"],"attempt":a["id"]}))
}

async fn session_view(c: &Value, d: &Value) -> Check<Value> {
    let sid = positive_id(d, "session")?;
    let intent = positive_id(d, "intent")?;
    let v = get(c, CHECKOUT, &format!("/v1/checkout-sessions/{sid}")).await?;
    let session = &v["session"];
    ensure(
        session["id"] == sid
            && session["request"] == checkout_request(d, intent)
            && session["money"] == money(amount(d)?)
            && unix(&session["expires_at"])? == d["expiresAt"].as_i64().ok_or(BAD)?,
    )?;
    Ok(v)
}

// Payments keeps the original immutable session after expiry. Only an
// expired, untouched draft may be renewed, without changing the attempt.
pub(crate) async fn prepare(env: &Env, row: &Value) -> Check<Value> {
    let c = config(env, row)?;
    let d = &row["data"];
    context(&c, CHECKOUT).await?;
    let (mut out, anchor) = if d["session"].is_null() {
        (issue(&c, d).await?, "initial")
    } else {
        let view = session_view(&c, d).await?;
        if view["status"] != "expired" || view["payment_status"] != "draft" {
            return Err(STATE);
        }
        context(&c, PAYMENT).await?;
        let snapshot = lifecycle(&c, d).await?;
        ensure(snapshot["status"] == "draft" && snapshot["revision"] == 0)?;
        (
            json!({"intent":d["intent"],"plan":d["plan"],"attempt":d["attempt"]}),
            positive_id(d, "session")?,
        )
    };
    let intent = positive_id(&out, "intent")?;
    let req = checkout_request(d, intent);
    let session = post(
        &c,
        CHECKOUT,
        "/v1/checkout-sessions",
        &req,
        &format!("business:{intent}:checkout:{anchor}"),
    )
    .await?;
    let id = positive_id(&session, "id")?;
    let expires = unix(&session["expires_at"])?;
    ensure(
        id != anchor
            && session["request"] == req
            && session["money"] == money(amount(d)?)
            && expires - unix(&session["created_at"])? == 900,
    )?;
    out["session"] = json!(id);
    out["expiresAt"] = json!(expires);
    out["status"] = json!("open");
    Ok(out)
}

async fn lifecycle(c: &Value, d: &Value) -> Check<Value> {
    let intent = positive_id(d, "intent")?;
    let s = get(
        c,
        PAYMENT,
        &format!("/v1/payment-intents/{intent}/lifecycle"),
    )
    .await?;
    validate_lifecycle(d, &s)?;
    Ok(s)
}

async fn command(c: &Value, d: &Value, kind: &str) -> Check<Value> {
    let intent = positive_id(d, "intent")?;
    let req = if kind == "capture" {
        json!({"kind":kind,"money":money(amount(d)?)})
    } else {
        json!({"kind":kind})
    };
    let s = post(
        c,
        PAYMENT,
        &format!("/v1/payment-intents/{intent}/lifecycle/commands"),
        &req,
        &format!("business:{intent}:{kind}"),
    )
    .await?;
    validate_lifecycle(d, &s)?;
    let op = &s["last_operation"];
    ensure(op["kind"] == kind && op["phase"] == "queued" && op["money"] == money(amount(d)?))?;
    ensure(
        s["status"]
            == if kind == "authorize" {
                "awaiting_authorization"
            } else {
                "capture_pending"
            },
    )?;
    Ok(s)
}

async fn route(c: &Value, d: &Value, s: &Value) -> Check<Value> {
    let intent = positive_id(d, "intent")?;
    let op = positive_id(&s["last_operation"], "id")?;
    let req = json!({"country":d["country"],"method":"card","require_partial_capture":false,
        "max_risk_bps":d["riskBps"],"exclude_routes":[]});
    let decision = post(
        c,
        PAYMENT,
        &format!("/v1/payment-intents/{intent}/routing/plan"),
        &req,
        &format!("business:{intent}:route"),
    )
    .await?;
    let id = positive_id(&decision, "id")?;
    ensure(
        decision["intent_id"] == intent
            && decision["request"] == req
            && decision["money"] == money(amount(d)?)
            && decision["environment"] == "sandbox"
            && decision["operation_id"] == op,
    )?;
    if decision["selected_route_id"] != d["routeID"] {
        return Err("PAYMENT_ROUTE_UNAVAILABLE");
    }
    Ok(
        json!({"status":"review","operationID":op,"authorizationOperationID":op,"decisionID":id,
        "routeID":decision["selected_route_id"],"lifecycleRevision":s["revision"],"lifecycleStatus":s["status"]}),
    )
}

// Explicit user consent queues one authorization only. Card tokens and
// service executor credentials never enter Business or this Worker.
pub(crate) async fn start(env: &Env, row: &Value) -> Check<Value> {
    let d = &row["data"];
    let c = config(env, row)?;
    context(&c, PAYMENT).await?;
    context(&c, CHECKOUT).await?;
    let current = session_view(&c, d).await?;
    if current["status"] != "open" || current["payment_status"] != "draft" {
        return Err(STATE);
    }
    let id = positive_id(d, "session")?;
    let methods = get(
        &c,
        CHECKOUT,
        &format!("/v1/checkout-sessions/{id}/payment-methods"),
    )
    .await?;
    if methods["session_id"] != id
        || !methods["methods"]
            .as_array()
            .is_some_and(|m| m.iter().any(|v| v == "card"))
    {
        return Err("PAYMENT_ROUTE_UNAVAILABLE");
    }
    let s = command(&c, d, "authorize").await?;
    route(&c, d, &s).await
}

// Explicit financial-operator action, separate from public checkout.
// No capture is submitted on refresh or on an ambiguous authorization.
pub(crate) async fn advance(env: &Env, row: &Value) -> Check<Value> {
    let d = &row["data"];
    let c = config(env, row)?;
    context(&c, PAYMENT).await?;
    let current = lifecycle(&c, d).await?;
    let op = &current["last_operation"];
    if current["status"] != "authorized"
        || op["kind"] != "authorize"
        || op["phase"] != "succeeded"
        || op["id"] != d["authorizationOperationID"]
        || op["provider_route"] != d["routeID"]
        || current["authorization_provider_id"] != op["provider_operation_id"]
        || !opaque(t(&current, "authorization_provider_id"))
        || minor(&current, "authorized_minor")? != amount(d)?
        || minor(&current, "captured_minor")? != 0
        || minor(&current, "released_minor")? != 0
    {
        return Err(STATE);
    }
    let s = command(&c, d, "capture").await?;
    ensure(s["last_operation"]["provider_route"] == d["routeID"])?;
    Ok(
        json!({"status":"review","operationID":s["last_operation"]["id"],
        "lifecycleRevision":s["revision"],"lifecycleStatus":s["status"]}),
    )
}

// This is a journal allocation inside Kepler, not a payout. The funding
// request is bound to the confirmed, registered capture event and cannot
// create an external payment. Never synthesize or allocate unknown money.
async fn allocate(c: &Value, d: &Value, s: &Value) -> Check<Value> {
    context(c, SETTLE).await?;
    let plan = positive_id(d, "plan")?;
    let path = format!("/v1/settlement/plans/{plan}");
    let page = get(
        c,
        SETTLE,
        &format!("{path}/funding-evidence?after=0&limit=2"),
    )
    .await?;
    let event = checked_capture(d, s, &page)?;
    let funding = if event["allocation"] == "unallocated" {
        let capture = positive_id(event, "capture_event_id")?;
        post(
            c,
            SETTLE,
            &format!("{path}/funding"),
            &json!({"capture_event_id":capture}),
            &format!("business:{plan}:{capture}"),
        )
        .await?
    } else {
        let id = positive_id(event, "funding_id")?;
        get(c, SETTLE, &format!("/v1/settlement/funding/{id}")).await?
    };
    positive_id(&funding, "id")?;
    positive_id(&funding, "journal_id")?;
    ensure(
        funding["capture_event_id"] == event["capture_event_id"]
            && funding["plan_id"] == plan
            && funding["money"] == money(amount(d)?)
            && (event["allocation"] == "unallocated"
                || (event["funding_id"] == funding["id"]
                    && event["journal_id"] == funding["journal_id"])),
    )?;
    Ok(funding)
}

async fn cases(c: &Value, d: &Value) -> Check<Vec<Value>> {
    context(c, REFUND).await?;
    let intent = positive_id(d, "intent")?;
    let mut all = Vec::new();
    let mut after = String::new();
    for _ in 0..5 {
        let page = get(
            c,
            REFUND,
            &format!("/v1/payment-intents/{intent}/returns?limit=10{after}"),
        )
        .await?;
        let rows = page.as_array().filter(|a| a.len() <= 10).ok_or(BAD)?;
        for item in rows {
            let id = positive_id(&item["case"], "id")?;
            if let Some(last) = all.last() {
                let v: &Value = last;
                ensure(t(&v["case"], "id") < id)?;
            }
            all.push(item.clone());
            after = format!("&after={id}");
        }
        if rows.len() < 10 {
            return Ok(all);
        }
    }
    Err(STATE)
}

pub(crate) async fn refresh(env: &Env, row: &Value) -> Check<Value> {
    let d = &row["data"];
    let c = config(env, row)?;
    context(&c, PAYMENT).await?;
    let s = lifecycle(&c, d).await?;
    if s["status"] == "awaiting_authorization"
        && s["last_operation"]["phase"] == "queued"
        && d["decisionID"].is_null()
    {
        // Recover a lost response to routing, never a second authorization.
        return route(&c, d, &s).await;
    }
    let mut cases_read = Vec::new();
    let mut funding = Value::Null;
    if s["status"] == "captured" {
        funding = allocate(&c, d, &s).await?;
        cases_read = cases(&c, d).await?;
    }
    context(&c, TRAVEL).await?;
    let booking = positive_id(&d["contract"], "booking_id")?;
    let base = format!("/v1/travel/bookings/{booking}");
    let v = get(&c, TRAVEL, &base).await?;
    let summary = get(&c, TRAVEL, &format!("{base}/collection-summary")).await?;
    project(d, &s, &v, &summary, &cases_read, &funding)
}
