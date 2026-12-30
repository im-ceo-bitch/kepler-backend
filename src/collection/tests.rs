use super::*;

fn id(i: u32) -> String {
    format!("00000000-0000-4000-8000-{i:012}")
}

fn captured() -> Value {
    json!({"intent":id(1),"accountID":id(2),"amountMinor":150000,"capturedMinor":150000,
        "onlineMinor":0,"refundedMinor":0,"postings":[],"returns":[],"status":"captured"})
}

fn report(key: &str, direction: &str, amount: i64) -> Value {
    let line = json!({"evidence_ref":key,"direction":direction,"money":{"currency":"USD","amount_minor":amount.to_string()},
        "occurred_at":"2031-02-10T01:02:03Z","target":null});
    json!({"statement":{"id":id(3),"revision":2,"input":{"account_id":id(2),"evidence_source":"ledger",
            "source_sha256":"a".repeat(64),"statement_ref":"day-42","lines":[line]}},
        "summary":{"statement_id":id(3),"revision":2,"account_id":id(2),"evidence_source":"ledger",
            "statement_ref":"day-42","matched":1,"blocking":0},
        "rows":[{"evidence_ref":key,"status":"matched","bank":line,"internal":line}]})
}
fn apply(d: &mut Value, r: &Value) -> bool {
    statement::apply(d, r, &id(3), "ledger")
}

#[test]
fn commands_never_accept_client_receipts_or_amount_overrides() {
    assert!(valid_request(
        &json!({"id":id(1),"revision":0,"action":"create","amountMinor":50})
    ));
    for bad in [
        json!({"action":"capture","amountMinor":100}),
        json!({"action":"settled"}),
        json!({"action":"refresh","status":"settled"}),
        json!({"action":"create","amountMinor":0}),
        json!({"action":"reconcile","statementID":"123"}),
        json!({"action":"refund"}),
        json!({"action":"reconcile","statementID":id(1),"matched":true}),
    ] {
        let mut q = json!({"id":id(1),"revision":0});
        merge(&mut q, bad);
        assert!(!valid_request(&q));
    }
}
#[test]
fn capture_and_reconcile_are_separate_owner_actions() {
    let mut row =
        json!({"canRefresh":1,"owner":0,"data":{"lifecycleStatus":"authorized","status":"review"}});
    assert_eq!(actions(&row, true, true), vec!["refresh"]);
    row["owner"] = json!(1);
    assert_eq!(actions(&row, true, false), vec!["refresh"]);
    assert_eq!(actions(&row, true, true), vec!["refresh", "capture"]);
    row["data"]["captureAttempt"] = json!(true);
    assert_eq!(actions(&row, true, true), vec!["refresh"]);
    row["data"] = captured();
    assert_eq!(actions(&row, true, true), vec!["refresh", "reconcile"]);
    assert!(actions(&row, false, true).is_empty());
    row["phase"] = json!("closed");
    assert!(actions(&row, true, true).is_empty());
}
#[test]
fn token_bound_to_live_link_and_no_internal_evidence_on_devices() {
    let row = json!({"now":99,"total":450000,"paid":449500,"reductionMinor":500,"canRefresh":1,
        "data":{"id":id(8),"status":"open","expiresAt":100,"tokenHash":"hidden","sealedToken":"hidden",
        "returns":[{"id":id(7),"evidence":"hidden"}],"contract":{"id":"hidden"},"postings":[{"statement":"hidden"}]}});
    let link = Some("live-link".to_string());
    let reply = view(&row, true, false, link.clone());
    assert_eq!(reply["item"]["url"], "live-link");
    assert_eq!(reply["dueMinor"], 0);
    assert!(!reply.to_string().contains("hidden"));
    for (enabled, sent) in [(true, true), (false, false)] {
        let v = view(&row, enabled, sent, link.clone());
        assert!(v["item"]["url"].is_null());
    }
    let mut expired = row.clone();
    expired["now"] = json!(100);
    assert!(view(&expired, true, false, link)["item"]["url"].is_null());
    assert_eq!(actions(&expired, true, false), vec!["refresh", "renew"]);
    assert_eq!(actions(&expired, true, true), vec!["refresh"]);
}
#[test]
fn bank_line_must_be_unambiguous_and_from_the_pinned_account() {
    let key = format!("iu8.capture.{}", id(1));
    let good = report(&key, "credit", 150000);
    let mut bad = vec![
        report(&key, "credit", 149999),
        report(&key, "debit", 150000),
        report("other", "credit", 150000),
    ];
    for (path, v) in [
        ("/summary/blocking", json!(1)),
        ("/summary/matched", json!(0)),
        ("/summary/account_id", json!(id(4))),
        ("/summary/revision", json!(1)),
        ("/summary/statement_ref", json!("other")),
        ("/statement/id", json!(id(4))),
        ("/statement/input/source_sha256", json!("malformed")),
        ("/statement/input/evidence_source", json!("other")),
        ("/statement/input/account_id", json!(id(4))),
        ("/rows/0/status", json!("unmatched")),
        ("/rows/0/internal/money/currency", json!("UZS")),
        ("/rows/0/bank/target", json!("other")),
    ] {
        let mut r = good.clone();
        *r.pointer_mut(path).unwrap() = v;
        bad.push(r)
    }
    for path in ["/rows", "/statement/input/lines"] {
        let mut r = good.clone();
        let lines = r.pointer_mut(path).unwrap().as_array_mut().unwrap();
        lines.push(lines[0].clone());
        bad.push(r);
    }
    for r in bad {
        let mut d = captured();
        assert!(!apply(&mut d, &r));
        assert_eq!(d, captured())
    }
    let mut d = captured();
    assert!(apply(&mut d, &good));
    assert!(!apply(&mut d, &good));
    assert_eq!(d["onlineMinor"], 150000);
}
#[test]
fn dispute_recovery_requires_prior_debit_and_independent_credit() {
    let mut d = captured();
    assert!(apply(
        &mut d,
        &report(&format!("iu8.capture.{}", id(1)), "credit", 150000)
    ));
    let won = report(&format!("iu8.recovery.{}", id(7)), "credit", 2500);
    d["returns"] = json!([{"id":id(7),"kind":"dispute","status":"won","amountMinor":2500}]);
    assert!(!apply(&mut d, &won));
    d["returns"][0]["status"] = json!("debited");
    let debit = report(&format!("iu8.dispute.{}", id(7)), "debit", 2500);
    assert!(apply(&mut d, &debit));
    assert!(!apply(&mut d, &debit));
    d["returns"][0]["status"] = json!("recovered");
    assert!(apply(&mut d, &won));
    assert!(!apply(&mut d, &won));
    assert_eq!(n(&d, "onlineMinor") - n(&d, "refundedMinor"), 150000);
}
