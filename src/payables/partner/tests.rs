use super::*;
fn id(i: u32) -> String {
    format!("00000000-0000-4000-8000-{i:012}")
}
fn settings() -> Value {
    json!({"org":"agency","tenant":id(1),"account_id":id(2),"mode":"sandbox-v1",
        "host":"payments-staging.iumrah.app","evidence_source":"feed",
        "settlement_token":"A","auditor_token":"B","access_id":"C","access_secret":"D",
        "suppliers":{"hotel":{"enabled":true,"supplier_ref":"hotel09","fee_bps":100,"fix_minor":20,"currency":"USD"}}})
}
fn sample() -> Value {
    let mut p = make_pin(
        &settings(),
        "hotel",
        "USD",
        &id(3),
        10001,
        121,
        "2026-12-01",
    )
    .unwrap();
    p["obligationID"] = json!(id(4));
    p["reservationID"] = json!(id(5));
    p
}
fn event_json(n: u32, cmd: Value) -> Value {
    json!({"id":id(n),"revision":n,"command":cmd,"audit":{"actor_id":id(6),"request_id":id(7),"correlation_id":id(8),"created_at":"2026-12-01T10:00:00Z"}})
}
fn debit() -> Value {
    json!({"direction":"debit","evidence_ref":format!("iu9.pay.{}",id(3)),"money":money(10001),
      "occurred_at":"2026-12-01T10:01:01Z","target":{"kind":"reservation","reservation_id":id(5),"supplier_ref":"hotel09"}})
}
fn cost() -> Value {
    json!({"direction":"debit","evidence_ref":format!("iu9.fee.{}",id(3)),"money":money(121),
      "occurred_at":"2026-12-01T10:01:01Z","target":null})
}
fn report(lines: Vec<Value>) -> Value {
    let rows:Vec<_>=lines.iter().map(|x|json!({"bank":x,"internal":x,"status":"matched","evidence_ref":x["evidence_ref"],"action":null})).collect();
    json!({"statement":{"id":id(9),"revision":11,"input":{"account_id":id(2),"evidence_source":"feed",
        "source_sha256":"a".repeat(64),"statement_ref":"in01","lines":lines}},
        "summary":{"statement_id":id(9),"revision":11,"account_id":id(2),"statement_ref":"in01",
        "evidence_source":"feed","matched":rows.len(),"blocking":0,"ready":0,"mismatch":0,"missing_bank":0},"rows":rows})
}
#[test]
fn only_sandbox_origin_separate_credentials_and_registered_beneficiary() {
    let c = settings();
    assert!(config(&c, "agency").is_ok());
    assert!(config(&c, "other").is_err());
    for (k, x) in [
        ("host", "payments-staging.iumrah.app.evil.test"),
        ("mode", "live"),
        ("settlement_token", "B"),
        ("account_id", "123"),
        ("evidence_source", ""),
    ] {
        let mut v = c.clone();
        v[k] = json!(x);
        assert!(config(&v, "agency").is_err());
    }
    assert!(offer(&c, "hotel", "SAR").is_err());
    assert!(offer(&c, "new", "USD").is_err());
}
#[test]
fn fee_rounding_and_quote_are_pinned() {
    let mut c = settings();
    assert_eq!(
        fee(&offer(&c, "hotel", "USD").unwrap(), 10001).unwrap(),
        121
    );
    assert!(fee(&offer(&c, "hotel", "USD").unwrap(), MAX).is_err());
    assert!(make_pin(&c, "hotel", "USD", &id(3), 10001, 120, "2026-12-01").is_err());
    let p = sample();
    assert!(!p.to_string().contains("token"));
    c["suppliers"]["hotel"]["fee_bps"] = json!(200);
    assert!(check_pin(&c, &p).is_ok());
    c["suppliers"]["hotel"]["supplier_ref"] = json!("changed");
    assert!(check_pin(&c, &p).is_err());
    c["suppliers"]["second"] = c["suppliers"]["hotel"].clone();
    assert!(offer(&c, "hotel", "USD").is_err());
}
#[test]
fn approval_and_unknown_hold_cannot_be_counted_as_payment() {
    let p = sample();
    let b = json!({"obligation":event_json(4,obligation(&p).unwrap()),"paid_minor":"10001","reserved_minor":"0",
        "unknown_minor":"0","outstanding_minor":"0","unreserved_minor":"0","canceled_minor":"0"});
    let mut h = json!({"reservation":event_json(5,hold(&p,&id(4)).unwrap()),"status":"confirmed"});
    assert!(confirmed(&p, &b, &h).is_ok());
    for k in ["unknown", "approved", "reserved", "released"] {
        h["status"] = json!(k);
        assert!(confirmed(&p, &b, &h).is_err())
    }
    h["status"] = json!("confirmed");
    h["reservation"]["command"]["obligation_id"] = json!(id(99));
    assert!(confirmed(&p, &b, &h).is_err());
}
#[test]
fn statement_needs_single_exact_payment_and_matching_fee() {
    let p = sample();
    let full = report(vec![debit(), cost()]);
    let proof = evidence(&p, &id(9), None, &full).unwrap();
    assert_eq!(proof["bankRef"], format!("iu9.pay.{}", id(3)));
    assert_eq!(proof["feeRef"], format!("iu9.fee.{}", id(3)));
    for lines in [
        vec![debit()],
        vec![debit(), debit(), cost()],
        vec![debit(), cost(), cost()],
    ] {
        assert!(evidence(&p, &id(9), None, &report(lines)).is_err());
    }
    for (path, x) in [
        ("/target/supplier_ref", json!("other")),
        ("/target/reservation_id", json!(id(22))),
        ("/money/amount_minor", json!("10000")),
        ("/money/currency", json!("SAR")),
        ("/direction", json!("credit")),
    ] {
        let mut d = debit();
        *d.pointer_mut(path).unwrap() = x;
        assert!(evidence(&p, &id(9), None, &report(vec![d, cost()])).is_err());
    }
    let mut f = cost();
    f["money"] = money(120);
    assert!(evidence(&p, &id(9), None, &report(vec![debit(), f])).is_err());
    for (path, x) in [
        ("/summary/blocking", json!(1)),
        ("/summary/evidence_source", json!("other")),
        ("/summary/revision", json!(2)),
        ("/statement/input/account_id", json!(id(23))),
        ("/statement/input/source_sha256", json!("abcd")),
        ("/rows/0/status", json!("ready")),
    ] {
        let mut d = full.clone();
        *d.pointer_mut(path).unwrap() = x;
        assert!(evidence(&p, &id(9), None, &d).is_err());
    }
}
#[test]
fn refund_must_identify_both_original_payment_and_its_return() {
    let mut p = sample();
    let key = format!("iu9.r.{}.{}", id(3), id(11));
    let r = report(vec![
        json!({"evidence_ref":key,"money":money(390),"target":null,"direction":"credit","occurred_at":"2026-12-02T12:00:00Z"}),
    ]);
    let a = evidence(&p, &id(9), Some((&id(11), 390)), &r).unwrap();
    assert_eq!(a["bankRef"], key);
    assert!(evidence(&p, &id(9), Some((&id(11), 391)), &r).is_err());
    assert!(evidence(&p, &id(9), Some((&id(12), 390)), &r).is_err());
    assert!(evidence(&p, &id(9), None, &r).is_err());
    p["id"] = json!(id(91));
    assert!(evidence(&p, &id(9), Some((&id(11), 390)), &r).is_err());
}
