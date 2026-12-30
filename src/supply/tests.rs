use super::*;
const RESOURCE: &str = "1485c5be-b256-4d5b-8eda-000000000003";
const CONTRACT: &str = "1485c5be-b256-4d5b-8eda-000000000004";
fn spec() -> Value {
    json!({"departure":"1485C5BE-B256-4D5B-8EDA-000000000001",
    "groupID":"1485c5be-b256-4d5b-8eda-000000000002","component":"hotel",
    "quantity":25,"startDay":22000,"endDay":22002,"source":"catalog",
    "listingID":RESOURCE,"listingRevision":1})
}
fn product() -> Value {
    json!({"id":RESOURCE,"revision":1,"code":"DOUBLE","component":"hotel","title":"Double",
     "currency":"USD","unit":"room_night","capacity":30,"startDay":22000,"endDay":22100,
     "tariffMinor":10000,"releaseDays":3,"cancelDays":5,"paymentDays":4,"holdMinutes":15,
     "depositBps":2500,"published":true,"archived":false,
     "exceptions":[{"startDay":22001,"endDay":22001,"capacity":25,"tariffMinor":11001}]})
}
fn signed(kind: &str) -> (Value, Value, Value) {
    let mut item = product();
    item["supplier"] = json!("hotel");
    let mut input = spec();
    input["source"] = json!("contract");
    input["contractID"] = json!(CONTRACT);
    input["contractRevision"] = json!(2);
    let rate = json!({"supplierOrg":"hotel","id":CONTRACT,"revision":2,"partnerName":"Hotel",
      "number":"K","kind":kind,"component":"hotel","currency":"USD","unit":"room_night",
      "quota":30,"tariffMinor":9000,"releaseDays":7,"paymentDays":12,"startDay":21900,"endDay":22100});
    (input, item, rate)
}
#[test]
fn dates_prices_and_disjoint_calendar() {
    let mut product = product();
    assert!(valid_stock(&product));
    let row = product["exceptions"][0].clone();
    product["exceptions"].as_array_mut().unwrap().push(row);
    assert!(!valid_stock(&product));
    product["exceptions"] = json!([]);
    for (k, v) in [
        ("id", json!("invalid")),
        ("capacity", json!(1.5)),
        ("holdMinutes", json!(0)),
        ("unit", json!("person")),
        ("extra", json!(1)),
        ("title", json!("\u{202e}Hotel")),
        ("currency", json!("GBP")),
    ] {
        let mut copy = product.clone();
        copy[k] = v;
        assert!(!valid_stock(&copy), "{k}");
    }
    let mut v = spec();
    assert!(valid_spec(&v));
    v["component"] = json!("flight");
    assert!(!valid_spec(&v));
    v["endDay"] = v["startDay"].clone();
    assert!(valid_spec(&v));
    v["manualName"] = json!("shadow");
    assert!(!valid_spec(&v));
}
#[test]
fn capacity_and_rounded_deposit_across_three_nights() {
    let listed = product();
    let usage = [json!({"day":22001,"physical":3,"allocated":0})];
    let q = Pricing {
        stock: &listed,
        contract: &Value::Null,
        usage: &usage,
        now: 0,
    }
    .calculate(&spec(), None)
    .unwrap();
    assert_eq!(q["totalMinor"], 775025);
    assert_eq!(q["depositMinor"], 193757);
    assert_eq!(q["days"][1]["available"], 22);
    assert_eq!(q["days"][1]["deficit"], 3);
    assert_eq!(q["days"][0]["deficit"], 0);
    assert_eq!(q["canHold"], false);
    assert_eq!(q["canRequest"], true);
    assert_eq!(q["releaseAt"], cutoff(22000, 3));
}
#[test]
fn price_needs_supplier_and_extra_does_not_use_allotment() {
    let (v, stock, rate) = signed("price");
    let calc = Pricing {
        stock: &stock,
        contract: &rate,
        usage: &[],
        now: 0,
    };
    assert_eq!(calc.calculate(&v, None).unwrap()["canHold"], false);
    assert_eq!(
        calc.calculate(&v, Some(12000)).unwrap()["totalMinor"],
        900000
    );
    let (v, stock, rate) = signed("quota");
    let usage = [json!({"day":22000,"allocated":9,"physical":0})];
    let calc = Pricing {
        stock: &stock,
        contract: &rate,
        usage: &usage,
        now: 0,
    };
    let q = calc.calculate(&v, None).unwrap();
    assert_eq!(q["days"][0]["deficit"], 4);
    assert_eq!(q["canHold"], false);
    assert_eq!(q["releaseAt"], cutoff(22000, 7));
    assert_eq!(calc.calculate(&v, Some(12000)).unwrap()["canHold"], true);
}
#[test]
fn guarantee_and_money_bound() {
    let (mut v, mut stock, mut rate) = signed("guarantee");
    let q = Pricing {
        stock: &stock,
        contract: &rate,
        usage: &[],
        now: 0,
    }
    .calculate(&v, None)
    .unwrap();
    assert_eq!(q["totalMinor"], 675000);
    assert_eq!(q["commitmentMinor"], 810000);
    assert_eq!(q["releaseAt"], cutoff(22000, 3));
    rate["quota"] = json!(100000);
    rate["tariffMinor"] = json!(1_000_000_000_000i64);
    assert!(Pricing {
        stock: &stock,
        contract: &rate,
        usage: &[],
        now: 0
    }
    .calculate(&v, None)
    .is_err());
    rate["kind"] = json!("quota");
    stock["supplier"] = json!("wrong");
    assert!(Pricing {
        stock: &stock,
        contract: &rate,
        usage: &[],
        now: 0
    }
    .calculate(&v, None)
    .is_err());
    v["listingID"] = Value::Null;
    v["listingRevision"] = Value::Null;
    assert!(Pricing {
        stock: &Value::Null,
        contract: &rate,
        usage: &[],
        now: 0
    }
    .calculate(&v, None)
    .is_err());
}
#[test]
fn cancellation_requires_supplier_and_release_clock_is_exclusive() {
    let mut q = Pricing {
        stock: &product(),
        contract: &Value::Null,
        usage: &[],
        now: cutoff(22000, 3),
    }
    .calculate(&spec(), None)
    .unwrap();
    assert_eq!(q["canHold"], false);
    q["canHold"] = json!(true);
    q["token"] = json!("a".repeat(64));
    let c = json!({"id":CONTRACT,"spec":spec(),"action":"hold","token":q["token"]});
    assert!(valid_command(&c, true));
    let mut item = product();
    item["supplier"] = json!("s");
    item["supplierName"] = json!("Hotel");
    let held = start_order(
        &c,
        &json!({"org":"b","name":"Buyer"}),
        &item,
        &Value::Null,
        &q,
        cutoff(22000, 3) - 30,
    )
    .unwrap();
    assert_eq!(held["expires"], cutoff(22000, 3));
    let submit = json!({"revision":1,"action":"submit"});
    assert!(transition(&held, &submit, "b", cutoff(22000, 3), None).is_err());
    let mut confirmed = held;
    confirmed["status"] = json!("confirmed");
    confirmed["expires"] = Value::Null;
    let cancel = json!({"revision":1,"action":"cancel"});
    assert!(transition(&confirmed, &cancel, "b", cutoff(22000, 5), None).is_err());
    let pending = transition(&confirmed, &cancel, "b", cutoff(22000, 5) - 1, None).unwrap();
    assert_eq!(pending["status"], "cancelPending");
    let change = json!({"revision":2,"action":"approveCancel","reference":"C-9"});
    assert!(transition(&pending, &change, "b", cutoff(22000, 5), None).is_err());
    assert_eq!(
        transition(&pending, &change, "s", cutoff(22000, 5), None).unwrap()["status"],
        "cancelled"
    );
}

#[test]
fn publication_requires_explicit_compatible_agreement_when_scoped() {
    let (v, mut stock, rate) = signed("quota");
    let check = |item: &Value| {
        Pricing {
            stock: item,
            contract: &rate,
            usage: &[],
            now: 0,
        }
        .calculate(&v, None)
    };
    stock["contractIDs"] = json!([]);
    assert_eq!(check(&stock), Err(CONFLICT));
    stock["contractIDs"] = json!([RESOURCE]);
    assert_eq!(check(&stock), Err(CONFLICT));
    stock["contractIDs"] = json!([CONTRACT]);
    assert_eq!(check(&stock).unwrap()["canHold"], true);
    let mut draft = product();
    draft["contractIDs"] = json!([CONTRACT, CONTRACT]);
    assert!(!valid_stock(&draft));
    draft["contractIDs"] = json!([]);
    assert!(valid_stock(&draft));
    draft["published"] = json!(false);
    assert!(!valid_stock(&draft));
}
