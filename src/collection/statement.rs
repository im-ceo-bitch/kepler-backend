//! Only exact, pre-matched evidence read from Kepler can reach the ledger.
//! The normalized reference is part of the sandbox clearing contract. Date
//! and amount alone are never identifiers. No statement writes on this path.
use super::*;

#[derive(Debug, PartialEq)]
pub(super) struct Movement {
    reference: String,
    pub(super) state: &'static str,
    amount: i64,
    credit: bool,
}
pub(super) fn movement(d: &Value) -> Option<Movement> {
    let amount = n(d, "amountMinor");
    if amount <= 0 || n(d, "capturedMinor") != amount || !uuid(t(d, "intent")) {
        return None;
    }
    if d["onlineMinor"] == 0 {
        return Some(Movement {
            reference: format!("iu8.capture.{}", t(d, "intent")),
            state: "settled",
            amount,
            credit: true,
        });
    }
    let entries = d["postings"].as_array()?;
    let has = |key: &str| entries.iter().any(|r| r["reference"] == key);
    for r in d["returns"].as_array()? {
        let id = t(r, "id");
        let value = n(r, "amountMinor");
        if !uuid(id) || !(1..=amount).contains(&value) {
            return None;
        }
        let debit = format!("iu8.dispute.{id}");
        let (key, state, credit) = match (t(r, "kind"), t(r, "status")) {
            ("refund", "succeeded") => (format!("iu8.refund.{id}"), "refunded", false),
            ("dispute", "debited" | "lost") => (debit, "reversed", false),
            ("dispute", "won" | "recovered") if has(&debit) => {
                (format!("iu8.recovery.{id}"), "settled", true)
            }
            _ => continue,
        };
        if !has(&key) {
            return Some(Movement {
                reference: key,
                state,
                credit,
                amount: value,
            });
        }
    }
    None
}

fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
}
pub(super) fn apply(d: &mut Value, report: &Value, statement: &str, source: &str) -> bool {
    let Some(m) = movement(d) else { return false };
    let head = &report["statement"];
    let input = &head["input"];
    let summary = &report["summary"];
    if !uuid(statement)
        || head["id"] != statement
        || summary["statement_id"] != statement
        || n(head, "revision") < 1
        || summary["revision"] != head["revision"]
        || !uuid(t(d, "accountID"))
        || input["account_id"] != d["accountID"]
        || summary["account_id"] != d["accountID"]
        || source.is_empty()
        || input["evidence_source"] != source
        || summary["evidence_source"] != source
        || !digest(t(input, "source_sha256"))
        || summary["blocking"] != 0
        || n(summary, "matched") < 1
        || t(input, "statement_ref").is_empty()
        || summary["statement_ref"] != input["statement_ref"]
    {
        return false;
    }
    let unique = |v: &Value| -> Option<usize> {
        let mut found = None;
        for (i, r) in v.as_array()?.iter().enumerate() {
            if r["evidence_ref"] == m.reference && found.replace(i).is_some() {
                return None;
            }
        }
        found
    };
    let (Some(i), Some(j)) = (unique(&report["rows"]), unique(&input["lines"])) else {
        return false;
    };
    let row = &report["rows"][i];
    let bank = &input["lines"][j];
    if row["status"] != "matched"
        || &row["bank"] != bank
        || row["bank"] != row["internal"]
        || bank["direction"] != (if m.credit { "credit" } else { "debit" })
        || !bank["target"].is_null()
        || bank["money"]["amount_minor"] != m.amount.to_string()
        || bank["money"]["currency"] != "USD"
        || t(bank, "occurred_at").is_empty()
    {
        return false;
    }
    let field = if m.credit {
        "onlineMinor"
    } else {
        "refundedMinor"
    };
    let Some(total) = n(d, field).checked_add(m.amount) else {
        return false;
    };
    let Some(entries) = d["postings"].as_array_mut() else {
        return false;
    };
    if entries.len() >= 100 || entries.iter().any(|r| r["reference"] == m.reference) {
        return false;
    }
    entries.push(json!({"statement":statement,"reference":m.reference,"source":source,"sha256":input["source_sha256"],
   "occurredAt":bank["occurred_at"],"amountMinor":m.amount,"direction":bank["direction"]}));
    d[field] = json!(total);
    d["status"] = json!(m.state);
    d["bankReference"] = json!(m.reference);
    d["issue"] = Value::Null;
    true
}
