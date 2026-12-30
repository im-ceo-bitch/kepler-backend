use super::*;

fn id(n: i64) -> String {
    format!("00000000-0000-4000-8000-{n:012}")
}
fn config_row() -> (Value, Value) {
    let cfg = json!({"org":"agency","mode":"sandbox-v1","tenant":id(1),"country":"UZ","host":"payments-sandbox.iumrah.app",
        "route_id":id(2),"account_id":id(3),"quotes":{"package":{"revision":1,
        "collection_account_id":id(4),"final_due_at":"2030-01-01T00:00:00Z","components":[
            {"unit_minor":100000,"reference_id":id(5),"payable_account_id":id(6),"service_kind":"hotel",
                "partner_id":id(7),"due_at":"2030-02-01T00:00:00Z"},
            {"unit_minor":50000,"reference_id":id(8),"payable_account_id":id(9),"service_kind":"platform_margin"}]}}});
    let r = json!({"org":"agency","id":id(10),"group_id":"package","group_revision":1,"party":3,"unit_minor":150000,
        "currency":"USD","total":450000,"paid":300000,"receipts":[{"kind":"collect","amountMinor":300000,"id":id(11)}]});
    (cfg, r)
}
fn pinned() -> Value {
    let (cfg, r) = config_row();
    let mut i = 11;
    let mut d = build_pin(&cfg, &r, || {
        i += 1;
        Some(id(i))
    })
    .unwrap();
    d["intent"] = json!(id(15));
    d["plan"] = json!(id(16));
    d["amountMinor"] = json!(150000);
    d["onlineMinor"] = json!(0);
    d
}
fn paid() -> (Value, Value, Value, Value, Value) {
    let d = pinned();
    let s = json!({"intent_id":id(15),"revision":6,"status":"captured","money":money(150000),
        "authorized_minor":"150000","captured_minor":"150000","released_minor":"0","authorization_provider_id":"opaque-processor-key",
        "last_operation":{"id":id(17),"kind":"capture","phase":"succeeded","provider_route":id(2),
        "provider_operation_id":"provider08","money":money(150000)}});
    let pos = |k: i64, n: i64| {
        json!({"component_id":id(k),"installment_id":id(14),"original_minor":(3*n).to_string(),
        "external_received_minor":(2*n).to_string(),"reduced_minor":"0","captured_allocated_minor":n.to_string(),
        "due_minor":"0","credit_required_minor":"0"})
    };
    let v = json!({"contract":{"id":id(10),"request":d["contract"]},"positions":[pos(12,100000),pos(13,50000)],
        "installments":[{"installment_id":id(14),"active_intent_id":null,"confirmed_captured_minor":"150000","unallocated_minor":"0"}]});
    let summary = json!({"booking_id":id(10),"currency":"USD","revision":1,"cash_minor":"300000","external_bank_minor":"0",
        "online_minor":"150000","unallocated_minor":"0","total_minor":"450000","active_attempts":0,"returns_blocked":false,
        "due_minor":"0","credit_required_minor":"0","status":"paid"});
    let fund = json!({"id":id(18),"plan_id":id(16),"money":money(150000),"journal_id":id(19),"capture_event_id":id(20),
        "shares":[{"component_id":id(12),"amount_minor":"100000"},{"component_id":id(13),"amount_minor":"50000"}]});
    (d, s, v, summary, fund)
}
#[test]
fn pinned_contract_is_scoped_to_tenant_and_receipts() {
    let (cfg, mut r) = config_row();
    r["data"] = pinned();
    assert!(checked_config(&cfg, &r).is_ok());
    for (field, different) in [
        ("host", json!("live.example.invalid")),
        ("mode", json!("live")),
        ("tenant", json!(id(2))),
        ("org", json!("sibling")),
        ("route_id", json!(id(1))),
        ("account_id", json!(id(1))),
    ] {
        let mut invalid = cfg.clone();
        invalid[field] = different;
        assert!(checked_config(&invalid, &r).is_err());
    }
    assert!(amount(&r["data"]).is_ok());
    assert_eq!(checkout_request(&r["data"], &id(15))["country"], "UZ");
    let (_, mut sale) = config_row();
    let receipt = sale["receipts"][0].clone();
    sale["receipts"].as_array_mut().unwrap().push(receipt);
    assert!(build_pin(&cfg, &sale, || Some(id(23))).is_err());
    sale["receipts"][1]["kind"] = json!("refund");
    assert!(build_pin(&cfg, &sale, || Some(id(24))).is_err());
}
#[test]
fn individual_sale_and_external_bank_receipt() {
    let (cfg, mut r) = config_row();
    r["party"] = json!(1);
    r["total"] = json!(150000);
    r["paid"] = json!(50000);
    r["receipts"][0]["kind"] = json!("bankReceipt");
    r["receipts"][0]["amountMinor"] = json!(50000);
    let mut x = 12;
    let d = build_pin(&cfg, &r, || {
        x += 1;
        Some(id(x))
    })
    .unwrap();
    assert_eq!(d["contract"]["kind"], "individual");
    assert_eq!(d["external"][0]["channel"], "external_bank");
    r["group_revision"] = json!(3);
    assert!(build_pin(&cfg, &r, || Some(id(13))).is_err());
}
#[test]
fn attempt_and_plan_must_preserve_original_accounts_and_shares() {
    let d = pinned();
    let mut defs = Vec::new();
    let mut shares = Vec::new();
    let mut components = Vec::new();
    for (i, c) in d["contract"]["components"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let mut def = c["definition"].clone();
        let budget = if i == 0 { "100000" } else { "50000" };
        def["rule"]["amount_minor"] = json!(budget);
        shares.push(json!({"component_id":def["id"],"amount_minor":budget}));
        components.push(json!({"definition":def,"initial_budget_minor":budget}));
        defs.push(def);
    }
    let mut a = json!({"id":id(22),"intent_id":id(15),"booking_id":id(10),"installment_id":id(14),
        "money":money(150000),"shares":shares,"settlement_plan":{"collection_account_id":id(4),"components":defs}});
    let mut p = json!({"id":id(16),"intent_id":id(15),"booking_id":id(10),"money":money(150000),
        "collection_account_id":id(4),"components":components});
    checked_attempt(&d, &a).unwrap();
    check_plan(&d, &a, &p).unwrap();
    p["components"][0]["initial_budget_minor"] = json!("0");
    assert!(check_plan(&d, &a, &p).is_err());
    a["settlement_plan"]["components"][0]["payable_account_id"] = json!(id(9));
    assert!(checked_attempt(&d, &a).is_err());
}
#[test]
fn allocation_requires_matching_registered_operation() {
    let (d, s, _, _, _) = paid();
    let mut page = json!({"intent_id":id(15),"plan_id":id(16),"currency":"USD","next_after":null,
        "entries":[{"money":money(150000),"sequence":6,"operation_id":id(17),"capture_event_id":id(20),
            "allocation":"unallocated","funding_id":null,"journal_id":null}]});
    checked_capture(&d, &s, &page).unwrap();
    page["entries"][0]["allocation"] = json!("unregistered");
    assert!(checked_capture(&d, &s, &page).is_err());
    page["entries"][0]["allocation"] = json!("unallocated");
    page["entries"][0]["operation_id"] = json!(id(21));
    assert!(checked_capture(&d, &s, &page).is_err());
}
#[test]
fn cash_3000_and_online_1500_reconcile_but_never_post_a_bank_entry() {
    let (d, s, v, z, f) = paid();
    let a = project(&d, &s, &v, &z, &[], &f).unwrap();
    assert_eq!(a["status"], "captured");
    assert_eq!(a["dueMinor"], 0);
    assert_eq!(a["capturedMinor"], 150000);
    assert!(a.get("onlineMinor").is_none());
    assert_eq!(a, project(&d, &s, &v, &z, &[], &f).unwrap());
    for (k, val) in [
        ("cash_minor", "300001"),
        ("online_minor", "149999"),
        ("currency", "EUR"),
        ("credit_required_minor", "1"),
    ] {
        let mut bad = z.clone();
        bad[k] = json!(val);
        assert!(project(&d, &s, &v, &bad, &[], &f).is_err());
    }
    let mut bad = s.clone();
    bad["last_operation"]["provider_route"] = json!(id(333));
    assert!(project(&d, &bad, &v, &z, &[], &f).is_err());
    let mut bad = v.clone();
    bad["positions"][0]["captured_allocated_minor"] = json!("99999");
    assert!(project(&d, &s, &bad, &z, &[], &f).is_err());
}
fn case(kind: &str, status: &str) -> Value {
    json!({"case":{"id":id(30),"kind":kind,"request":{"intent_id":id(15),"money":money(10000)},
        "plan_id":id(16),"route_id":id(2),"payment_ref":"opaque-processor-key"},"revision":2,"status":status})
}
#[test]
fn dispute_and_recovery_leave_gross_untouched() {
    let (mut d, s, v, mut z, f) = paid();
    z["status"] = json!("review");
    z["returns_blocked"] = json!(true);
    let a = project(&d, &s, &v, &z, &[case("dispute", "debited")], &f).unwrap();
    assert_eq!(a["disputedMinor"], 10000);
    assert_eq!(a["capturedMinor"], 150000);
    d["returns"] = a["returns"].clone();
    z["status"] = json!("paid");
    z["returns_blocked"] = json!(false);
    let mut won = case("dispute", "won");
    assert!(project(&d, &s, &v, &z, &[won.clone()], &f).is_err());
    won["revision"] = json!(3);
    let b = project(&d, &s, &v, &z, &[won], &f).unwrap();
    assert_eq!(b["disputedMinor"], 0);
    assert_eq!(b["returnedMinor"], 0);
}
#[test]
fn refund_needs_case_and_travel_position() {
    let (d, s, mut v, mut z, f) = paid();
    let r = case("refund", "succeeded");
    assert!(project(&d, &s, &v, &z, std::slice::from_ref(&r), &f).is_err());
    v["positions"][0]["reduced_minor"] = json!("10000");
    v["positions"][0]["refunded_minor"] = json!("10000");
    z["online_minor"] = json!("140000");
    z["total_minor"] = json!("440000");
    let a = project(&d, &s, &v, &z, &[r], &f).unwrap();
    assert_eq!(a["voluntaryMinor"], 10000);
    assert_eq!(a["capturedMinor"], 150000);
}
