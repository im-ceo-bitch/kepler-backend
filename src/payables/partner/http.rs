use super::*;
use crate::collection::{kepler_call as call, kepler_context as context};
use worker::Env;

const OP: &str = "settlement_operator";
const AUDIT: &str = "financial_auditor";
fn settings(env: &Env, org: &str) -> Check<Value> {
    let raw = env
        .secret("KEPLER_SUPPLIER_PAY_CONFIG")
        .map_err(|_| CONFIG)?
        .to_string();
    let all = serde_json::from_str(&raw).map_err(|_| CONFIG)?;
    Ok(config(&all, org)?.clone())
}
pub(in crate::payables) fn tenant(env: &Env, org: &str) -> Option<String> {
    Some(t(&settings(env, org).ok()?, "tenant").to_owned())
}
pub(in crate::payables) fn available(
    env: &Env,
    org: &str,
    supplier: &str,
    currency: &str,
) -> Option<Value> {
    offer(&settings(env, org).ok()?, supplier, currency).ok()
}
pub(in crate::payables) fn pin(
    env: &Env,
    org: &str,
    supplier: &str,
    currency: &str,
    id: &str,
    amount: i64,
    charge: i64,
) -> Check<Value> {
    let c = settings(env, org)?;
    let now = chrono::DateTime::from_timestamp_millis(js_sys::Date::now() as i64).ok_or(CONFIG)?;
    make_pin(
        &c,
        supplier,
        currency,
        id,
        amount,
        charge,
        &now.date_naive().to_string(),
    )
}
// POSTs have immutable command keys. Retrying a partially acknowledged
// pair cannot create a second obligation or a competing hold.
pub(in crate::payables) async fn reserve(env: &Env, org: &str, p: &Value) -> Check<Value> {
    let c = settings(env, org)?;
    check_pin(&c, p)?;
    context(&c, OP).await?;
    let path = "/v1/treasury/events";
    let id = t(p, "id");
    let cmd = obligation(p)?;
    let b = call(
        &c,
        OP,
        path,
        Some(&cmd),
        Some(&format!("iu9.obligate.{id}")),
    )
    .await?;
    let oid = event(&b, &cmd)?;
    let cmd = hold(p, oid)?;
    let r = call(&c, OP, path, Some(&cmd), Some(&format!("iu9.reserve.{id}"))).await?;
    let rid = event(&r, &cmd)?;
    ensure(
        oid != rid
            && b["revision"].as_i64() < r["revision"].as_i64()
            && (p["obligationID"].is_null() || p["obligationID"] == oid)
            && (p["reservationID"].is_null() || p["reservationID"] == rid),
    )?;
    let mut result = p.clone();
    result["obligationID"] = json!(oid);
    result["reservationID"] = json!(rid);
    Ok(result)
}
// Kepler's approver, statement importer and recorder work independently.
// A successful reserve, approval or ready statement cannot post a debit.
pub(in crate::payables) async fn verify(
    env: &Env,
    org: &str,
    p: &Value,
    statement: &str,
    refund: Option<(&str, i64)>,
) -> Check<Value> {
    let c = settings(env, org)?;
    check_pin(&c, p)?;
    let oid = t(p, "obligationID");
    let rid = t(p, "reservationID");
    ensure(uuid(oid) && uuid(rid) && uuid(statement))?;
    context(&c, AUDIT).await?;
    let r = call(
        &c,
        AUDIT,
        &format!("/v1/treasury/reservations/{rid}"),
        None,
        None,
    )
    .await?;
    if matches!(t(&r, "status"), "reserved" | "approved" | "unknown") {
        return Err("PAYOUT_CHECK_REQUIRED");
    }
    let b = call(
        &c,
        AUDIT,
        &format!("/v1/treasury/obligations/{oid}"),
        None,
        None,
    )
    .await?;
    confirmed(p, &b, &r)?;
    let report = call(
        &c,
        AUDIT,
        &format!("/v1/treasury/statements/{statement}"),
        None,
        None,
    )
    .await?;
    evidence(p, statement, refund, &report)
}
