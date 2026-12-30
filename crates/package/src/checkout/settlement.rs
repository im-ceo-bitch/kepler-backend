//! Preview from the server-stored booking and verified ledger. No funds move.
use chrono::DateTime;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn present(v: &Value) -> bool {
    !text(v).trim().is_empty()
}

pub fn requirements(
    snapshot: &Value,
    saved: u64,
    publications: &[Value],
    manual: &[Value],
    audit: &[Value],
) -> Vec<Value> {
    let counts = if snapshot["input"]["travelers"].is_object() {
        &snapshot["input"]["travelers"]
    } else {
        &snapshot["travelers"]
    };
    let count = counts["adults"]
        .as_u64()
        .unwrap_or(1)
        .max(1)
        .saturating_add(counts["children"].as_u64().unwrap_or(0))
        .saturating_add(counts["infants"].as_u64().unwrap_or(0))
        .max(saved)
        .min(60);
    let services = snapshot["includedServices"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let has = |v: &str| services.iter().any(|s| s == v);
    let mut published = HashSet::new();
    let mut revoked = HashMap::new();
    for item in publications {
        let kind = text(&item["document_kind"]);
        let slots =
            serde_json::from_str::<Vec<String>>(text(&item["slots_json"])).unwrap_or_default();
        for key in slots {
            if key.split(':').next() != Some(kind) {
                continue;
            }
            match text(&item["publication_status"]) {
                "published" => {
                    published.insert(key);
                }
                "revoked" => {
                    let at = text(&item["updated_at"]);
                    let entry = revoked.entry(key).or_insert(at);
                    *entry = at.max(*entry)
                }
                _ => (),
            }
        }
    }
    let manual: HashMap<_, _> = manual
        .iter()
        .map(|v| (text(&v["requirement_key"]), v))
        .collect();
    // Audit order is chronological. The last visa decision supersedes older decisions.
    let audit: HashMap<_, _> = audit
        .iter()
        .map(|v| {
            (
                text(&v["target_id"]),
                if v["action"] == "document_requirement_refused" {
                    "refused"
                } else {
                    "submitted"
                },
            )
        })
        .collect();
    let mut out = Vec::new();
    let mut add = |key: String, kind: &str, label: String, position: Option<u64>| {
        let ready = published.contains(&key);
        let state = if ready {
            "published"
        } else if let Some(state) = audit.get(key.as_str()).filter(|_| kind == "visa") {
            *state
        } else if revoked.get(&key).is_some_and(|at| {
            manual
                .get(key.as_str())
                .is_none_or(|m| *at > text(&m["updated_at"]))
        }) {
            "needs_correction"
        } else {
            manual
                .get(key.as_str())
                .map(|v| text(&v["state"]))
                .unwrap_or("pending")
        };
        out.push(json!({"key":key,"kind":kind,"label":label,"travelerPosition":position,"ready":ready,"state":state}));
    };
    if has("flight") || present(&snapshot["route"]["originCode"]) || present(&snapshot["flight"]) {
        for i in 1..=count {
            add(
                format!("ticket:outbound:{i}"),
                "ticket",
                format!("Авиабилет туда · Паломник {i}"),
                Some(i),
            );
            add(
                format!("ticket:inbound:{i}"),
                "ticket",
                format!("Авиабилет обратно · Паломник {i}"),
                Some(i),
            );
        }
    }
    if has("makkahHotel") || present(&snapshot["hotelNames"]["makkah"]) {
        add(
            "voucher:makkah".into(),
            "voucher",
            "Ваучер Мекки".into(),
            None,
        )
    }
    if has("madinahHotel")
        || (present(&snapshot["hotelNames"]["madinah"])
            && snapshot["input"]["includeMadinah"] != false)
    {
        add(
            "voucher:madinah".into(),
            "voucher",
            "Ваучер Медины".into(),
            None,
        )
    }
    for i in 1..=count {
        if services.is_empty() || has("visa") {
            add(format!("visa:{i}"), "visa", format!("Виза · {i}"), Some(i))
        }
        if has("insurance") {
            add(
                format!("insurance:{i}"),
                "insurance",
                format!("Страховка · {i}"),
                Some(i),
            )
        }
    }
    out
}

#[derive(Clone, Copy)]
pub struct Ledger {
    pub due: Option<i64>,
    pub paid: i64,
    pub refunded: i64,
    pub satisfied: bool,
    pub reconciliation_required: bool,
}
#[derive(Clone, Copy)]
pub struct Context<'a> {
    pub ledger: Ledger,
    pub status: &'a str,
    pub now_ms: i64,
    pub requested_at: &'a str,
    pub start: &'a str,
    pub pickup_date: &'a str,
    pub pickup_time: &'a str,
    pub requirements: &'a [Value],
}
fn instant(value: &str) -> Option<i64> {
    Some(DateTime::parse_from_rfc3339(value).ok()?.timestamp_millis())
}
fn riyadh(date: &str, time: &str) -> Option<i64> {
    if date.len() != 10 || time.len() != 5 {
        return None;
    }
    instant(&format!("{date}T{time}:00+03:00"))
}
fn cents(value: &Value) -> Option<i64> {
    let n = value.as_f64()?;
    (n.is_finite() && (0.0..=250_000.0).contains(&n)).then(|| (n * 100.0).round() as i64)
}
fn visa(amount: i64, requirements: &[Value]) -> (Option<i64>, &'static str) {
    let visas = requirements
        .iter()
        .filter(|r| r["kind"] == "visa")
        .collect::<Vec<_>>();
    if visas.is_empty() {
        return (None, "supplier_review");
    }
    if visas
        .iter()
        .any(|v| matches!(text(&v["state"]), "refused" | "needs_correction"))
    {
        return (None, "visa_manual_review");
    }
    let base = amount / visas.len() as i64;
    let extra = amount % visas.len() as i64;
    let mut refund = 0;
    for (i, v) in visas.iter().enumerate() {
        if v["ready"] != true && !matches!(text(&v["state"]), "submitted" | "published") {
            refund += base + i64::from((i as i64) < extra)
        }
    }
    (Some(refund), "visa_submission")
}
pub fn preview(report: &Value, ctx: Context<'_>) -> Value {
    let ledger = ctx.ledger;
    let fallback = || json!({"ok":true,"available":false,"reason":"LEGACY_PRICE_REVIEW_REQUIRED","items":[],"paidCents":ledger.paid,"refundedCents":ledger.refunded});
    if report["version"] != "trip-summary-v2"
        || report["currency"].as_str().is_some_and(|v| v != "USD")
    {
        return fallback();
    }
    let Some(components) = report["components"]
        .as_array()
        .filter(|items| !items.is_empty() && items.len() <= 256)
    else {
        return fallback();
    };
    let Some(support_cap) = cents(&report["supportAmountUsd"]) else {
        return fallback();
    };
    let Some(total) = cents(&report["totalUsd"]) else {
        return fallback();
    };
    let effective = instant(ctx.requested_at).unwrap_or(ctx.now_ms);
    let started = matches!(ctx.status, "in_trip" | "completed");
    let before = !started && riyadh(ctx.start, "00:00").is_some_and(|t| effective < t);
    let pickup = riyadh(ctx.pickup_date, ctx.pickup_time).filter(|t| !started && effective < *t);
    let mut items = Vec::new();
    let mut known = 0;
    let mut keys = HashSet::new();
    for line in components {
        let Some(amount) = cents(&line["amountUsd"]) else {
            return fallback();
        };
        let code = text(&line["code"]);
        let label = text(&line["label"]);
        if code.is_empty() || label.is_empty() || !keys.insert(code) {
            return fallback();
        }
        let (refund, reason) = match text(&line["cancellationPolicy"]) {
            "visa_submission" => visa(amount, ctx.requirements),
            "full_before_service" if before => (Some(amount), "before_service"),
            "transfer_24h" if pickup.is_some() => {
                let fee = if pickup.is_some_and(|t| effective <= t - 86_400_000) {
                    0
                } else {
                    amount.min(10_000)
                };
                (Some(amount - fee), "transfer_24h")
            }
            _ => (None, "supplier_review"),
        };
        known += refund.unwrap_or_default();
        items.push(json!({"code":code,"label":label,"amountCents":amount,"refundCents":refund,"reason":reason}));
    }
    let support = ((known * 9 + 50) / 100).min(support_cap);
    let verified = ledger.satisfied
        && !ledger.reconciliation_required
        && ledger.due == Some(total)
        && ledger.paid >= total
        && ledger.refunded == 0
        && ctx.status != "cancelled";
    let estimated = verified.then_some((known + support).min(ledger.paid));
    json!({"ok":true,"available":true,"items":items,"knownCents":known,"supportCents":support,
 "estimateCents":estimated,"paidCents":ledger.paid,"refundedCents":ledger.refunded,"manualReview":true,"paymentFeeRefundCents":null})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checkout::{allowed_media_key, Action};
    fn report() -> Value {
        json!({"version":"trip-summary-v2","currency":"USD","totalUsd":1000,"supportAmountUsd":50,
        "components":[
         {"code":"visa","label":"Visa","amountUsd":250.01,"cancellationPolicy":"visa_submission"},
         {"code":"transfers","label":"Taxi","amountUsd":140,"cancellationPolicy":"transfer_24h"},
         {"code":"guide","label":"Guide","amountUsd":50,"cancellationPolicy":"full_before_service"},
         {"code":"flight","label":"Flight","amountUsd":475,"cancellationPolicy":"supplier_tariff"}
        ]})
    }
    fn context(req: &[Value]) -> Context<'_> {
        Context {
            ledger: Ledger {
                due: Some(100000),
                paid: 100000,
                refunded: 0,
                satisfied: true,
                reconciliation_required: false,
            },
            requirements: req,
            status: "booking_confirmed",
            now_ms: instant("2026-12-29T12:00:00Z").unwrap(),
            requested_at: "",
            start: "2026-12-30",
            pickup_date: "2026-12-30",
            pickup_time: "15:00",
        }
    }
    #[test]
    fn distributes_remainder_to_the_first_visas() {
        let visas = requirements(
            &json!({"input":{"travelers":{"adults":2}}}),
            0,
            &[],
            &[],
            &[json!({"target_id":"visa:2","action":"document_requirement_submitted"})],
        );
        let p = preview(&report(), context(&visas));
        assert_eq!(p["items"][0]["refundCents"], 12501);
        assert_eq!(p["knownCents"], 31501);
        assert_eq!(p["supportCents"], 2835);
        assert_eq!(p["estimateCents"], 34336);
        assert_eq!(p["items"][3]["reason"], "supplier_review");
        assert!(p["items"][3]["refundCents"].is_null());
        assert!(p["paymentFeeRefundCents"].is_null());
        assert_eq!(p["manualReview"], true);
    }
    #[test]
    fn cutoff_and_request_clock() {
        let mut ctx = context(&[]);
        let get = |c| preview(&report(), c)["items"][1]["refundCents"].clone();
        assert_eq!(get(ctx), 14000);
        ctx.now_ms += 1;
        assert_eq!(get(ctx), 4000);
        ctx.now_ms += 86_400_000;
        assert!(get(ctx).is_null());
        ctx.requested_at = "2026-12-29T12:00:00.000Z";
        assert_eq!(get(ctx), 14000);
        ctx.pickup_time = "";
        assert!(get(ctx).is_null());
        ctx.pickup_time = "15:00";
        ctx.status = "in_trip";
        assert!(get(ctx).is_null());
        ctx.status = "booking_confirmed";
        ctx.requested_at = "2026-12-29T21:00:00Z";
        assert!(preview(&report(), ctx)["items"][2]["refundCents"].is_null());
    }
    #[test]
    fn refund_guard_and_support_cap() {
        let mut ctx = context(&[]);
        let mut r = report();
        r["supportAmountUsd"] = json!(1);
        assert_eq!(preview(&r, ctx)["supportCents"], 100);
        ctx.ledger.refunded = 1;
        assert!(preview(&r, ctx)["estimateCents"].is_null());
        ctx.ledger.refunded = 0;
        ctx.ledger.reconciliation_required = true;
        assert!(preview(&r, ctx)["estimateCents"].is_null());
        ctx.ledger.reconciliation_required = false;
        ctx.ledger.due = Some(99999);
        assert!(preview(&r, ctx)["estimateCents"].is_null());
        ctx.ledger.due = Some(100000);
        ctx.status = "cancelled";
        assert!(preview(&r, ctx)["estimateCents"].is_null());
        ctx.status = "payment_pending";
        ctx.ledger.satisfied = false;
        assert!(preview(&r, ctx)["estimateCents"].is_null());
    }
    #[test]
    fn revoked_refused_and_published_visas() {
        let snapshot =
            json!({"includedServices":["visa","insurance","flight","makkahHotel","madinahHotel"]});
        let mut docs = vec![
            json!({"document_kind":"visa","slots_json":"[\"visa:1\"]","publication_status":"revoked","updated_at":"2026-01-02"}),
        ];
        let mut manual =
            vec![json!({"requirement_key":"visa:1","state":"pending","updated_at":"2026-01-01"})];
        let mut audit = Vec::new();
        let q = requirements(&snapshot, 2, &docs, &manual, &audit);
        assert_eq!(q.len(), 10);
        assert_eq!(q[6]["state"], "needs_correction");
        assert_eq!(
            preview(&report(), context(&q))["items"][0]["reason"],
            "visa_manual_review"
        );
        manual[0]["updated_at"] = json!("2026-01-04");
        assert_eq!(
            requirements(&snapshot, 2, &docs, &manual, &audit)[6]["state"],
            "pending"
        );
        audit.push(json!({"target_id":"visa:1","action":"document_requirement_refused"}));
        assert_eq!(
            requirements(&snapshot, 2, &docs, &manual, &audit)[6]["state"],
            "refused"
        );
        docs[0]["publication_status"] = json!("published");
        let q = requirements(&snapshot, 2, &docs, &manual, &audit);
        assert_eq!(q[6]["state"], "published");
        assert_eq!(
            preview(&report(), context(&q))["items"][0]["refundCents"],
            12500
        );
        docs[0]["document_kind"] = json!("ticket");
        assert_eq!(
            requirements(&snapshot, 2, &docs, &manual, &audit)[6]["state"],
            "refused"
        );
    }
    #[test]
    fn no_visa_without_selection_and_no_guess_for_legacy_prices() {
        let req = requirements(&json!({"includedServices":["flight"]}), 2, &[], &[], &[]);
        assert_eq!(req.len(), 4);
        assert_eq!(preview(&Value::Null, context(&req))["available"], false);
        assert!(preview(&report(), context(&req))["items"][0]["refundCents"].is_null());
        let mut r = report();
        r["components"][0]["amountUsd"] = json!(-1);
        assert_eq!(preview(&r, context(&req))["available"], false);
    }
    #[test]
    fn legacy_and_current_media_are_scoped() {
        let id = "IUM-2026-AA23456";
        let valid = |a, k| allowed_media_key(a, id, k);
        let receipt = Action::ReceiptFile("test");
        assert!(valid(
            receipt,
            "private/receipts/IUM-2026-AA23456/receipt.jpg"
        ));
        assert!(valid(receipt, "receipts/IUM-2026-AA23456/receipt.jpg"));
        assert!(valid(
            Action::Qr,
            "private/payment-qr/IUM-2026-AA23456/q.png"
        ));
        assert!(valid(
            Action::Document("doc"),
            "private/travel-documents/IUM-2026-AA23456/1.pdf"
        ));
        for k in [
            "https://example.invalid",
            "private/passports/IUM-2026-AA23456/1.png",
            "private/receipts/IUM-2026-BA23456/receipt.jpg",
            "private/receipts/IUM-2026-AA23456/../photo",
            "private/receipts/IUM-2026-AA23456/../passport.png",
            "private/receipts/IUM-2026-AA23456/../../q",
            "private/receipts/IUM-2026-AA23456/abc%2fdef",
        ] {
            assert!(!valid(receipt, k))
        }
    }
}
