use super::*;

fn id(i: u32) -> String {
    format!("00000000-0000-4000-8000-{i:012}")
}
fn scope() -> Value {
    json!({"revision":0,"now":864000,"uid":"owner","org":"buyer","cashMinor":3000,"bankMinor":30000})
}
fn order(i: u32) -> Value {
    json!({"id":id(i),"supplier":"hotel","supplierName":"Hotel","currency":"USD",
  "totalMinor":1000,"depositMinor":250,"mode":"hybrid","_valid":1,"_status":"confirmed","_closed":0,
  "_book":1,"_orderSeq":i,"partner":{"recipient":"resort","feeBps":125,"fixMinor":1}})
}
fn bill() -> Value {
    json!({"number":"H-9","channel":"manual","id":id(5),"orderIDs":[id(1),id(2)],"supplier":"hotel","dueDay":20})
}
fn book(mut records: Vec<Value>) -> Book {
    records.push(bill());
    Book::load(scope(), vec![order(1), order(2)], records).unwrap()
}
fn pay() -> Value {
    json!({"id":id(10),"action":"pay","revision":0,"supplier":"hotel","channel":"manual","account":"bank",
 "amountMinor":1010,"feeMinor":9,"allocations":[],"recipient":"Hotel","reference":"BANK-42"})
}
fn allocate(id1: u32, x: i64) -> Value {
    json!({"id":id(12),"revision":0,"action":"allocate","paymentID":id(10),
 "allocations":[{"orderID":id(id1),"amountMinor":x}]})
}
#[test]
fn cumulative_advance_is_conserved_across_partial_allocations() {
    let first = book(vec![]).pay(&pay()).unwrap()["data"].clone();
    let second = book(vec![first]).adjust(&allocate(1, 505)).unwrap()["data"].clone();
    assert_eq!(second["availableMinor"], 505);
    let b = book(vec![second]);
    assert!(b.adjust(&allocate(1, 496)).is_err());
    let third = b.adjust(&allocate(2, 505)).unwrap();
    assert_eq!(third["data"]["availableMinor"], 0);
    assert_eq!(third["amount"], 0);
    assert_eq!(third["data"]["allocations"][0]["_fee"], 4);
    assert_eq!(third["data"]["allocations"][1]["_fee"], 5);
    assert!(book(vec![third["data"].clone()])
        .adjust(&allocate(2, 1))
        .is_err());
}
#[test]
fn supplier_credit_never_reopens_an_allocated_order() {
    let first = book(vec![]).pay(&pay()).unwrap()["data"].clone();
    let second = book(vec![first]).adjust(&allocate(1, 1000)).unwrap()["data"].clone();
    let q = json!({"id":id(13),"action":"refund","paymentID":id(10),"orderID":id(1),"amountMinor":600,"reference":"CREDIT-01"});
    let refund = book(vec![second]).adjust(&q).unwrap();
    assert_eq!(refund["kind"], "refund");
    let result = book(vec![refund["data"].clone()]);
    assert!(result.adjust(&q).is_err());
    assert_eq!(result.bills[0]["paidMinor"], 1000);
    assert_eq!(result.bills[0]["refundedMinor"], 600);
    assert_eq!(result.payments[0]["availableMinor"], 10);
}
#[test]
fn tender_channel_and_fee_checked_even_before_dispatch() {
    let b = book(vec![]);
    let mut q = pay();
    q["channel"] = json!("kepler");
    q["recipient"] = json!("resort");
    q["feeMinor"] = json!(14);
    assert!(b.pay(&q).is_err());
    q.as_object_mut().unwrap().remove("reference");
    let e = b.pay(&q).unwrap();
    assert_eq!(e["kind"], "hold");
    assert_eq!(e["data"]["availableMinor"], 0);
    for (k, v) in [
        ("feeMinor", json!(13)),
        ("recipient", json!("other")),
        ("account", json!("cash")),
    ] {
        let mut bad = q.clone();
        bad[k] = v;
        assert!(b.pay(&bad).is_err())
    }
    q["allocations"] =
        json!([{"orderID":id(1),"amountMinor":1000},{"orderID":id(2),"amountMinor":10}]);
    assert!(b.pay(&q).is_err());
}
#[test]
fn invoice_rejects_cross_supplier_currency_and_closed_orders() {
    let mut cmd = bill();
    cmd["action"] = json!("invoice");
    cmd["revision"] = json!(0);
    cmd.as_object_mut().unwrap().remove("supplier");
    validate(&cmd).unwrap();
    for (key, v) in [
        ("supplier", json!("another")),
        ("currency", json!("SAR")),
        ("_closed", json!(1)),
        ("_valid", json!(0)),
        ("mode", json!("iumrah")),
    ] {
        let mut other = order(2);
        other[key] = v;
        assert!(Book::load(scope(), vec![order(1), other], vec![])
            .unwrap()
            .invoice(&cmd)
            .is_err())
    }
    let b = Book::load(scope(), vec![order(1), order(2)], vec![]).unwrap();
    assert!(b.invoice(&cmd).is_ok());
    cmd["orderIDs"] = json!([id(1), id(1)]);
    assert!(b.invoice(&cmd).is_err());
}
#[test]
fn no_client_proofs_or_service_tokens() {
    for k in [
        "status",
        "feeBps",
        "actor",
        "_pin",
        "bankRef",
        "currency",
        "saleID",
        "statementID",
    ] {
        let mut q = pay();
        q[k] = json!("forged");
        assert!(validate(&q).is_err());
    }
    let v =
        public(json!({"payments":[{"_pin":"sensitive","allocations":[{"_fee":55}]}],"_receipt":1}));
    assert_eq!(v, json!({"payments":[{"allocations":[{}]}]}));
    assert!(!ref_ok("IU9.pay.456"));
    assert!(!ref_ok("iu8.refund.123"));
}
#[test]
fn deferral_requires_later_date_and_contract_terms() {
    let mut q = json!({"id":id(20),"action":"defer","invoiceID":id(5),"revision":0,"dueDay":21,"terms":"Addendum 3"});
    let b = book(vec![]);
    assert_eq!(b.invoice(&q).unwrap()["data"]["dueDay"], 21);
    q["dueDay"] = json!(20);
    assert!(b.invoice(&q).is_err());
    q["dueDay"] = json!(22);
    q["terms"] = json!("");
    assert!(b.invoice(&q).is_err());
}

#[test]
fn settling_an_unallocated_advance_exposes_no_bank_proof() {
    let book = book(vec![]);
    let mut p = pay();
    p["channel"] = json!("kepler");
    p["recipient"] = json!("resort");
    p["feeMinor"] = json!(14);
    p.as_object_mut().unwrap().remove("reference");
    let mut held = book.pay(&p).unwrap()["data"].clone();
    held["status"] = json!("reserved");
    held["_pin"] = json!({"tenant":"sensitive"});
    let proof = json!({"bankRef":"iu9.pay.ref","account":"sensitive"});
    let r = book.verified(&json!({"action":"reconcile","id":id(20)}),held,proof).unwrap();
    assert_eq!(r["amount"],1010);
    assert_eq!(r["data"]["availableMinor"],1010);
    let page=Book::load(scope(),vec![order(1)],vec![r["data"].clone()]).unwrap().view();
    assert_eq!(page["payments"][0]["status"],"paid");
    assert!(!page.to_string().contains("sensitive"));
}
