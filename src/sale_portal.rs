//! Employee attestation against official records. No portal or payment API calls.
//! A newer payment or an edited questionnaire cannot inherit an earlier check.
use crate::{
    active_sale_crypto as crypto,
    business_http::{fail, query},
};
use serde::Deserialize;
use serde_json::{json, Value};
use worker::{D1Database, Env, Response, Result};

const READ: &str = include_str!("sale_portal/snapshot.sql");
const RECORD: &str = include_str!("sale_portal/record.sql");
const PAYMENT: &str = include_str!("sale_portal/payment.sql");

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Command {
    expected_revision: i64,
    kind: String,
    confirmed: bool,
    amount_minor: i64,
    registration: Option<String>,
    contract: Option<String>,
    invoice: Option<String>,
    receipt: Option<String>,
    day: Option<i64>,
}

fn valid_number(value: &str) -> bool {
    (1..=80).contains(&value.len())
        && value.bytes().any(|c| c.is_ascii_alphanumeric())
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'/' | b'.' | b'_'))
}

fn aad(a: &[&str], version: i64, seq: i64) -> String {
    format!("sale-portal:v1:{}:{}:{version}:{seq}", a[2], a[3])
}
async fn read(db: &D1Database, a: &[&str]) -> Result<Option<Value>> {
    query(db, READ, a)?.first::<Value>(None).await
}

pub(crate) async fn can_reserve(db: &D1Database, a: &[&str]) -> Result<bool> {
    Ok(read(db, a)
        .await?
        .is_some_and(|r| r["ready"] == 1 && r["state"] == "draft"))
}
pub(crate) async fn can_finish(db: &D1Database, a: &[&str]) -> Result<bool> {
    Ok(read(db, a)
        .await?
        .is_some_and(|r| r["ready"] == 1 && r["reconciled"] == 1 && r["state"] == "reserved"))
}

async fn decode(env: &Env, a: &[&str], version: i64, seq: i64, cipher: &Value) -> Result<Value> {
    let Some(value) = cipher.as_str().filter(|v| !v.is_empty()) else {
        return Ok(Value::Null);
    };
    crypto::open(env, &aad(a, version, seq), value)
        .await
        .and_then(|v| serde_json::from_str(&v).ok())
        .ok_or_else(|| worker::Error::RustError("PORTAL_VAULT_UNAVAILABLE".to_owned()))
}

pub(crate) async fn snapshot(db: &D1Database, env: &Env, a: &[&str]) -> Result<Value> {
    let Some(r) = read(db, a).await? else {
        return Ok(Value::Null);
    };
    if r["state"] == "cancelled" {
        return Ok(Value::Null);
    }
    let version = r["version"].as_i64().unwrap_or(0);
    let last = r["last_entry"].as_i64().unwrap_or(0);
    let docs = decode(env, a, version, 0, &r["evidence"]).await?;
    let payment = decode(env, a, version, last, &r["payment_evidence"]).await?;
    let ready = r["ready"] == 1;
    Ok(json!({
        "region":r["region"], "scope":r["scope"], "checked":r["checked"],
        "documents":docs,"payment":payment,"paidMinor":r["paid"],
        "paymentChecked":r["payment_checked"], "canReserve":ready,
        "canFinish":ready && r["reconciled"]==1 && r["state"]=="reserved"
    }))
}

fn reject(status: u16, code: &str) -> Result<Option<Response>> {
    fail(status, code).map(Some)
}

pub(crate) async fn write(
    db: &D1Database,
    env: &Env,
    a: &[&str],
    s: &Value,
    body: &Value,
) -> Result<Option<Response>> {
    let Ok(c) = serde_json::from_value::<Command>(body.clone()) else {
        return reject(422, "INVALID_PORTAL_CHECK");
    };
    let Some(r) = read(db, a).await? else {
        return reject(403, "ACCESS_DENIED");
    };
    if s["revision"] != c.expected_revision
        || r["revision"] != c.expected_revision
        || r["state"] == "cancelled"
    {
        return reject(409, "SALE_CHANGED");
    }
    let amount = c.amount_minor.to_string();
    let rev = c.expected_revision.to_string();
    let today = ((js_sys::Date::now() / 1000.0 + 18000.0) / 86400.0).floor() as i64;
    if !c.confirmed
        || c.amount_minor <= 0
        || (c.kind != "other" && !c.day.is_some_and(|d| (0..=today).contains(&d)))
    {
        return reject(422, "INVALID_PORTAL_CHECK");
    }
    let saved = match c.kind.as_str() {
        "payment" => {
            let Some(receipt) = c.receipt.as_deref().filter(|v| valid_number(v)) else {
                return reject(422, "INVALID_PORTAL_RECEIPT");
            };
            if c.invoice.is_some()
                || c.contract.is_some()
                || c.registration.is_some()
                || r["paid"] != c.amount_minor
            {
                return reject(422, "INVALID_PORTAL_RECEIPT");
            }
            let Some(seq) = r["last_entry"].as_i64() else {
                return reject(409, "PAYMENT_REQUIRED");
            };
            let Some(version) = r["version"].as_i64() else {
                return reject(409, "PORTAL_CHECK_REQUIRED");
            };
            let evidence = json!({"receipt":receipt,"day":c.day,"amountMinor":c.amount_minor});
            let Some(cipher) =
                crypto::seal(env, &aad(a, version, seq), &evidence.to_string()).await
            else {
                return reject(503, "PORTAL_VAULT_UNAVAILABLE");
            };
            query(
                db,
                PAYMENT,
                &[
                    a[0],
                    a[1],
                    a[2],
                    a[3],
                    &rev,
                    &cipher,
                    &amount,
                    &seq.to_string(),
                ],
            )?
            .first::<Value>(None)
            .await?
        }
        "uz" | "other" => {
            if r["total"] != c.amount_minor || c.receipt.is_some() {
                return reject(422, "INVALID_PORTAL_AMOUNT");
            }
            let (sealed, key) = if c.kind == "uz" {
                let (Some(reg), Some(contract), Some(invoice)) = (
                    c.registration.as_deref(),
                    c.contract.as_deref(),
                    c.invoice.as_deref(),
                ) else {
                    return reject(422, "INVALID_PORTAL_DOCUMENTS");
                };
                if ![reg, contract, invoice].iter().all(|v| valid_number(v)) {
                    return reject(422, "INVALID_PORTAL_DOCUMENTS");
                }
                let evidence = json!({"registration":reg,"contract":contract,"invoice":invoice,"day":c.day,"amountMinor":c.amount_minor});
                let Some(cipher) = crypto::seal(
                    env,
                    &aad(a, c.expected_revision + 1, 0),
                    &evidence.to_string(),
                )
                .await
                else {
                    return reject(503, "PORTAL_VAULT_UNAVAILABLE");
                };
                let key = kepler_identity::sha256_hex(&format!(
                    "portal-invoice:v1:{}:{}",
                    a[2],
                    invoice.to_ascii_uppercase()
                ));
                (cipher, key)
            } else {
                if r["region"] != "unknown"
                    || c.invoice.is_some()
                    || c.contract.is_some()
                    || c.registration.is_some()
                    || c.day.is_some()
                {
                    return reject(422, "PORTAL_CHECK_REQUIRED");
                }
                (String::new(), String::new())
            };
            query(
                db,
                RECORD,
                &[
                    a[0], a[1], a[2], a[3], &rev, &c.kind, &sealed, &key, &amount,
                ],
            )?
            .first::<Value>(None)
            .await?
        }
        _ => return reject(422, "INVALID_PORTAL_CHECK"),
    };
    if saved.is_none() {
        return reject(409, "PORTAL_CHECK_CONFLICT");
    }
    Ok(None)
}
