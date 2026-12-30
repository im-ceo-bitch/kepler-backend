use super::*;

fn scenario(bank: i64, cap: i64) -> (Value, Value, Value) {
    let d = json!({"valid":1,"currency":"USD","now":1800000000,"phase":"planned","bankMinor":bank,
 "budgetMinor":50000,"limitMinor":cap,"uid":"u","decision":0,"changes":0,"plan":1,"book":1,"serial":1,"tenant":"demo"});
    let s = json!({"groupID":"g","component":"flight","assignee":"Manager","people":3,"dueDay":22000,"confirmed":0});
    let o = json!({"id":"aaaa0000-1111-4333-8555-aaaaaaaaaaaa","group_id":"g","component":"flight","currency":"USD",
 "status":"held","verified":1,"tariff":{"feeBps":125,"fixMinor":7},"totalMinor":10001,"depositMinor":2500,"initialMinor":10001,
 "expires":1800000300,"cancelAt":1800000100,"paymentAt":1800000050,"token":"offer","revision":1,"approved":0});
    (d, s, o)
}
fn desk(d: Value, s: Value, orders: Vec<Value>) -> Snapshot {
    Snapshot::build(|_| "b".repeat(64), d, vec![s], orders).unwrap()
}
fn command(action: &str) -> Value {
    json!({"action":action,"id":"ab120000-1111-4333-8555-aaaaaaaaaaaa","witness":"b".repeat(64)})
}
#[test]
fn a_second_line_cannot_spend_reserved_deposit_or_exceed_total_limit() {
    let (d, s, o) = scenario(5265, 40000);
    let mut second = o.clone();
    second["id"] = json!("bbbb0000-1111-4333-8555-aaaaaaaaaaaa");
    let book = desk(d.clone(), s.clone(), vec![o.clone(), second.clone()]);
    let rows = &book.view["services"][0]["orders"];
    assert_eq!(rows[0]["feeMinor"], 133);
    assert_eq!(rows[0]["issue"], "eligible");
    assert_eq!(rows[1]["issue"], "funds");
    assert_eq!(book.view["neededMinor"], 5266);
    assert_eq!(
        book.prepare(&command("run")).unwrap()["orders"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let mut less = d;
    less["limitMinor"] = json!(20267);
    assert_eq!(
        desk(less, s, vec![o, second]).view["services"][0]["orders"][1]["issue"],
        "limit"
    );
}
#[test]
fn expired_and_unverified_quotes_cannot_be_overridden() {
    let (d, s, mut o) = scenario(50000, 50000);
    o["approved"] = json!(1);
    for (k, v, reason) in [
        ("verified", json!(0), "supplier"),
        ("tariff", Value::Null, "channel"),
        ("expires", d["now"].clone(), "expired"),
        ("currency", json!("EUR"), "currency"),
        ("status", json!("recorded"), "manual"),
        ("status", json!("pending"), "confirmation"),
        ("commitmentMinor", json!(70000), "policy"),
    ] {
        let mut x = o.clone();
        x[k] = v;
        let book = desk(d.clone(), s.clone(), vec![x]);
        assert_eq!(book.view["services"][0]["orders"][0]["issue"], reason);
        assert_eq!(book.prepare(&command("run")), Err(BLOCKED))
    }
}
#[test]
fn specific_risk_requires_specific_approval_but_never_changes_the_ceiling() {
    let (d, s, mut o) = scenario(50000, 50000);
    o["initialMinor"] = json!(9999);
    let mut approve = command("approve");
    approve["orderID"] = o["id"].clone();
    let book = desk(d.clone(), s.clone(), vec![o.clone()]);
    assert_eq!(book.prepare(&approve).unwrap()["token"], "offer");
    assert_eq!(book.prepare(&command("run")), Err(BLOCKED));
    approve["orderID"] = json!("bbbb0000-1111-4333-8555-aaaaaaaaaaaa");
    assert_eq!(book.prepare(&approve), Err(BLOCKED));
    o["approved"] = json!(1);
    let mut d = d;
    d["limitMinor"] = json!(10001);
    assert_eq!(
        desk(d, s, vec![o]).view["services"][0]["orders"][0]["issue"],
        "limit"
    )
}
#[test]
fn funds_before_and_after_due_date_use_only_remaining_principal() {
    let (mut d, s, mut o) = scenario(9000, 50000);
    o["status"] = json!("confirmed");
    o["reference"] = json!("vendor");
    o["feeCap"] = json!(133);
    o["paidMinor"] = json!(2500);
    o["charged"] = json!(20);
    let bill = desk(d.clone(), s.clone(), vec![o.clone()]);
    assert_eq!(bill.view["neededMinor"], 0);
    d["now"] = o["paymentAt"].clone();
    let due = desk(d, s, vec![o]);
    assert_eq!(due.view["neededMinor"], 7614);
    assert_eq!(due.view["services"][0]["orders"][0]["issue"], "payment");
}
#[test]
fn owner_witness_and_server_only_fields() {
    let (d, s, o) = scenario(10000, 20000);
    let book = desk(d, s, vec![o]);
    let mut c = command("limit");
    c["limitMinor"] = json!(50001);
    assert_eq!(book.prepare(&c), Err("FULFILLMENT_LIMIT"));
    c["witness"] = json!("c".repeat(64));
    assert_eq!(book.prepare(&c), Err(CHANGED));
    c["ready"] = json!(true);
    assert_eq!(book.prepare(&c), Err(INVALID));
    assert!(!book.view.to_string().contains("tariff"));
    assert!(!book.view.to_string().contains("token"));
}
