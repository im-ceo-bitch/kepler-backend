//! Scan retention is independent of reservations, cash and the verified travel form.
//! Access is denied by SQL at expiration even if scheduled cleanup has not run yet.
use crate::{
    active_sale_crypto as crypto,
    active_sale_http::{aad, t},
    business_http::{fail, query},
};
use serde::Deserialize;
use serde_json::Value;
use worker::{D1Database, Env, Response, Result};

pub(crate) const REVIEW: &str = include_str!("sale_privacy/review.sql");
pub(crate) const ERASE: &str = include_str!("sale_privacy/erase.sql");
pub(crate) const TRAVELERS: &str = include_str!("sale_privacy/travelers.sql");
const DISCOVER: &str = include_str!("sale_privacy/discover.sql");
const SCHEDULED: &str = include_str!("sale_privacy/scheduled.sql");
const CLEANUP: &str = include_str!("sale_privacy/cleanup.sql");

#[derive(Deserialize)]
struct Due {
    org: String,
    sale: String,
    slot: i64,
}

async fn process(db: &D1Database, rows: Vec<Due>) -> Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let mut writes = Vec::with_capacity(rows.len());
    for row in rows {
        writes.push(query(
            db,
            CLEANUP,
            &[&row.org, &row.sale, &row.slot.to_string()],
        )?);
    }
    db.batch(writes).await?;
    Ok(())
}

pub(crate) async fn on_access(db: &D1Database, args: &[&str; 4]) -> Result<()> {
    let rows = query(db, DISCOVER, args)?
        .all()
        .await?
        .results::<Due>()?;
    process(db, rows).await
}

/// Internal scheduled invocation only. The D1 batch revalidates every candidate.
pub(crate) async fn sweep(db: &D1Database) -> Result<()> {
    let rows = db.prepare(SCHEDULED).all().await?.results::<Due>()?;
    process(db, rows).await
}

/// The encrypted records are deliberately not searchable by passport. Compare within
/// this one sale (bounded to 20 people); a concurrent edit makes the parent CAS fail.
pub(crate) async fn validate(
    db: &D1Database,
    env: &Env,
    args: &[&str],
    sale: &Value,
    slot: i64,
    body: &Value,
) -> Result<Option<Response>> {
    let uploading = !body["pages"].is_null() || !body["jpeg"].is_null();
    if !(1..=sale["party"].as_i64().unwrap_or(0)).contains(&slot) {
        return fail(422, "INVALID_SLOT").map(Some);
    }
    if !body.as_object().is_some_and(|o| {
        o.keys().all(|k| {
            matches!(
                k.as_str(),
                "expectedRevision"
                    | "fields"
                    | "consent"
                    | "pages"
                    | "jpeg"
                    | "scanConsent"
                    | "retentionDays"
            )
        })
    }) || !body["fields"].as_object().is_some_and(|o| {
        o.iter().all(|(k, v)| {
            k == "verified"
                || (v.is_null()
                    && matches!(k.as_str(), "issueDate" | "issuingCountry" | "placeOfBirth"))
                || v.as_str().is_some_and(|s| s.len() <= 480 && s == s.trim())
        })
    }) || ["birth", "expiry"]
        .iter()
        .any(|k| t(&body["fields"], k).len() != 10)
        || !matches!(t(&body["fields"], "issueDate").len(), 0 | 10)
    {
        return fail(422, "INVALID_TRAVELER").map(Some);
    }
    if !uploading
        && ((!body["scanConsent"].is_null() && body["scanConsent"] != false)
            || (!body["retentionDays"].is_null()
                && !matches!(body["retentionDays"].as_i64(), Some(7 | 30 | 90))))
    {
        return fail(422, "INVALID_DOCUMENT").map(Some);
    }
    if uploading
        && (body["scanConsent"] != true
            || !matches!(body["retentionDays"].as_i64(), Some(7 | 30 | 90)))
    {
        return fail(422, "SCAN_CONSENT_REQUIRED").map(Some);
    }
    if (!body["pages"].is_null() && !body["pages"].is_array())
        || (!body["jpeg"].is_null() && !body["jpeg"].is_string())
    {
        return fail(422, "INVALID_DOCUMENT").map(Some);
    }
    let rows = query(db, TRAVELERS, args)?
        .all()
        .await?
        .results::<Value>()?;
    let fields = &body["fields"];
    for row in rows {
        let i = row["slot"].as_i64().unwrap_or(0);
        let Some(raw) =
            crypto::open(env, &aad(sale, &format!("traveler:{i}")), t(&row, "data")).await
        else {
            return fail(503, "DOCUMENT_VAULT_UNAVAILABLE").map(Some);
        };
        let Ok(previous) = serde_json::from_str::<Value>(&raw) else {
            return fail(503, "DOCUMENT_VAULT_UNAVAILABLE").map(Some);
        };
        let same_number = t(&previous, "passport").eq_ignore_ascii_case(t(fields, "passport"));
        if i != slot {
            if same_number {
                return fail(422, "DUPLICATE_PASSPORT").map(Some);
            }
        } else if row["attached"] == 1 {
            let changed = !same_number
                || [
                    "firstName",
                    "lastName",
                    "birth",
                    "sex",
                    "nationality",
                    "issuingCountry",
                    "expiry",
                    "issueDate",
                    "placeOfBirth",
                ]
                .iter()
                .any(|key| !t(&previous, key).eq_ignore_ascii_case(t(fields, key)));
            // Legacy binary JPEG is a single object. Never silently overwrite it or
            // combine it with a PDF whose identity or retention interval differs.
            let incompatible =
                uploading && (row["readable"] != 1 || row["jpeg"] == 1 || body["jpeg"].is_string());
            if changed || incompatible {
                return fail(409, "ERASE_SCAN_FIRST").map(Some);
            }
        }
    }
    Ok(None)
}

// Recheck the lease *and* the caller's authority after decryption, including a
// revocation or replacement on a different device while the request was in flight.
pub(crate) async fn still_readable(
    db: &D1Database,
    args: &[&str; 4],
    slot: i64,
    sale: &Value,
) -> Result<bool> {
    let sql =
        "SELECT 1 AS ok FROM kb_scan_lease l JOIN kb_active_sale s ON s.org=l.org AND s.id=l.sale
      JOIN kb_native_access a ON a.org=s.org AND a.uid=s.actor
      WHERE a.hash=?1 AND a.device=?2 AND a.role IN ('owner','admin','operator')
      AND s.org=?3 AND s.id=?4 AND s.state<>'cancelled' AND s.revision=CAST(?6 AS INTEGER)
      AND l.slot=CAST(?5 AS INTEGER) AND l.quarantined=0 AND l.expires>unixepoch()";
    let [h, d, org, id] = *args;
    let revision = sale["revision"].as_i64().unwrap_or(-1).to_string();
    Ok(
        query(db, sql, &[h, d, org, id, &slot.to_string(), &revision])?
            .first::<Value>(None)
            .await?
            .is_some(),
    )
}
