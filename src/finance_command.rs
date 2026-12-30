//! Strict wire validation before any monetary operation. Authorization, request state,
//! cash availability and open receivables are checked again inside one SQL write.
use serde_json::Value;

pub(crate) struct Command {
    pub args: [String; 10],
}
impl Command {
    pub fn parse(value: &Value) -> Option<Self> {
        let obj = value.as_object()?;
        if !obj.keys().all(|k| {
            matches!(
                k.as_str(),
                "revision"
                    | "id"
                    | "kind"
                    | "amountMinor"
                    | "note"
                    | "saleID"
                    | "groupID"
                    | "reference"
                    | "target"
                    | "source"
            )
        }) {
            return None;
        }
        let revision = value["revision"]
            .as_u64()
            .filter(|n| *n <= 9_007_199_254_740_991)?;
        let id = value["id"].as_str()?;
        let kind = value["kind"].as_str()?;
        let amount = value["amountMinor"].as_u64().filter(|n| {
            *n <= if kind == "count" {
                9_007_199_254_740_991
            } else {
                500_000_000
            }
        })?;
        let note = value["note"].as_str()?;
        if !crate::active_sale_payment_projection::uuid(id)
            || note.chars().count() > 160
            || note.chars().any(char::is_control)
        {
            return None;
        }
        let field = |k: &str| match obj.get(k) {
            None => Some(""),
            Some(v) => v.as_str().filter(|v| {
                (1..=100).contains(&v.len())
                    && v.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            }),
        };
        let (sale, group, r, target, source) = (
            field("saleID")?,
            field("groupID")?,
            field("reference")?,
            field("target")?,
            field("source")?,
        );
        if (!r.is_empty() && !crate::active_sale_payment_projection::uuid(r))
            || (!sale.is_empty() && !crate::active_sale_payment_projection::uuid(sale))
            || (!group.is_empty()
                && !crate::active_sale_payment_projection::uuid(&group.to_ascii_lowercase()))
        {
            return None;
        }
        let has_note = !note.trim().is_empty();
        let shape = (
            !sale.is_empty(),
            !group.is_empty(),
            !r.is_empty(),
            !target.is_empty(),
            !source.is_empty(),
        );
        let valid = match (kind, shape) {
            ("policy", (false, false, false, true, false)) => {
                amount == 0 && matches!(target, "owner" | "managers" | "cashier" | "hybrid")
            }
            ("grant" | "revoke", (false, false, false, true, false)) => amount == 0,
            ("opening", (false, false, false, true, false)) => amount > 0 && has_note,
            ("request", (true, false, false, false, false)) => amount > 0,
            ("collect", (true, false, _, false, false)) => amount > 0,
            ("bankReceipt", (true, false, false, false, false)) => amount > 0 && has_note,
            ("refund", (true, false, false, false, true)) => amount > 0 && has_note,
            ("recoverCash", (false, false, false, false, true)) => amount > 0 && has_note,
            ("handover", (false, false, false, true, false)) => amount > 0,
            ("accept" | "cancel", (false, false, true, false, false)) => amount == 0,
            ("deposit", (false, false, false, false, false)) => amount > 0,
            ("count", (false, false, false, false, false)) => true,
            ("invoice", (false, _, false, false, false)) => amount > 0 && has_note,
            ("settle", (false, false, true, false, true)) => amount > 0,
            ("expense", (false, _, false, false, true)) => amount > 0 && has_note,
            _ => false,
        };
        valid.then(|| Self {
            args: [
                revision.to_string(),
                id.into(),
                kind.into(),
                amount.to_string(),
                sale.into(),
                group.to_ascii_uppercase(),
                r.into(),
                target.into(),
                source.into(),
                note.trim().into(),
            ],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn rejects_untrusted_transaction_fields() {
        let valid = json!({"id":"00000000-0000-4000-8000-000000000001","revision":8,"kind":"collect","amountMinor":105,
                          "saleID":"00000000-0000-4000-8000-000000000002","note":" receipt "});
        assert_eq!(Command::parse(&valid).unwrap().args[9], "receipt");
        for (key, bad) in [
            ("actor", json!("owner")),
            ("org", json!("agency")),
            ("amountMinor", json!(1.2)),
            ("amountMinor", json!(-10)),
            ("amountMinor", json!(0)),
            ("amountMinor", json!(500_000_001)),
            ("amountMinor", json!("100")),
            ("paid", json!(true)),
            ("target", json!("bank")),
            ("kind", json!("credit")),
            ("source", json!("bank")),
            ("revision", Value::Null),
            ("note", json!("line\n2")),
            ("note", json!("a".repeat(161))),
        ] {
            let mut altered = valid.clone();
            altered[key] = bad;
            assert!(Command::parse(&altered).is_none(), "{key}");
        }
    }
    #[test]
    fn reversal_requires_reason_and_source() {
        let mut v = json!({"id":"00000000-0000-4000-8000-000000000001","revision":0,"kind":"refund",
        "saleID":"00000000-0000-4000-8000-000000000002","note":"","amountMinor":500,"source":"bank"});
        assert!(Command::parse(&v).is_none());
        v["note"] = json!("Ошибка ввода");
        assert!(Command::parse(&v).is_some());
        v.as_object_mut().unwrap().remove("source");
        assert!(Command::parse(&v).is_none());
    }
}
