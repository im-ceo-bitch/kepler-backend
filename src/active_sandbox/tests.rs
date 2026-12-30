use super::*;

const SALE: &str = "f17e5a1e-0000-4000-8000-100000000001";
const EVENT: &str = "20000000-0000-4000-8000-000000000002";

#[test]
fn no_client_fields_or_arbitrary_amounts() {
    let mut request = json!({"id":SALE,"mode":"manual","party":20});
    assert_eq!(create_input(&request).unwrap(), (SALE.into(), "manual", 20));
    request["passport"] = json!("fake");
    assert!(create_input(&request).is_none());
    for (id, mode, party) in [(EVENT, "manual", 1), (SALE, "other", 1), (SALE, "hybrid", 21),
                              (SALE, "iumrah", 0)] {
        assert!(create_input(&json!({"id":id,"mode":mode,"party":party})).is_none());
    }
    for bad in [json!({"action":"verify"}),json!({"action":"verify","slot":21}),
                json!({"action":"cash","amountMinor":0}),json!({"action":"online","amountMinor":2.5}),
                json!({"action":"close","amountMinor":1}),json!({"action":"contact","email":"x"}),
                json!({"action":"unknown"}),json!({"action":"cash","amountMinor":5,"slot":1})] {
        let mut invalid = bad;
        invalid["id"] = json!(EVENT);
        invalid["expectedRevision"] = json!(1);
        assert!(Command::parse(&invalid).is_none());
    }
}

#[test]
fn traveler_confirmation_and_payment_guards() {
    let mut s = json!({"mode":"manual","phase":"draft","party":2,"has_contact":0,"revision":2});
    let mut history = vec![];
    let d = detail(&s, &history, json!({}));
    assert!(d["contact"].is_null());
    assert_eq!(d["travelers"][1]["fields"]["verified"],false);
    assert_eq!(d["sandbox"]["allowed"], json!(["contact","cancel"]));
    s["has_contact"] = json!(1);
    history.push(json!({"action":"verify","at":10,"slot":1}));
    let check = |slot| {
        let payload = json!({"id":EVENT,"action":"verify","expectedRevision":2,"slot":slot});
        Command::parse(&payload).unwrap().valid(&s, &history)
    };
    assert!(!check(1) && check(2) && !check(3));
    history.push(json!({"action":"verify","at":11,"slot":2}));
    assert_eq!(allowed(&s, &history), ["reserve","cancel"]);
    assert_eq!(detail(&s, &history, Value::Null)["travelers"][1]["verifiedAt"],11);
    for p in ["closed","cancelled"] {
        s["phase"] = json!(p);
        assert!(allowed(&s, &history).is_empty());
    }
}

#[test]
fn routes_and_financial_closure() {
    for (mode, fee, steps) in [
        ("manual", 0, vec!["direct","documents"]),
        ("hybrid", 420, vec!["direct","order","confirm","pay","reconcile","documents"]),
        ("iumrah", 2000, vec!["order","confirm","pay","reconcile","documents"]),
    ] {
        let mut history = vec![];
        let mut s = json!({"mode":mode,"phase":"reserved","party":2,"cash_paid":0,"cash_due":300000});
        assert_eq!(allowed(&s, &history), ["cash","online"]);
        s["cash_paid"] = json!(10_000);
        s["cash_due"] = json!(290_000);
        for step in steps {
            assert_eq!(allowed(&s, &history), ["cash","online",step]);
            history.push(json!({"action":step}));
        }
        let v = detail(&s, &history, Value::Null);
        assert_eq!(v["sandbox"]["feeMinor"],fee);
        assert_eq!(v["sandbox"]["profitMinor"],100_000-fee);
        for (phase,next) in [("documents","gather"),("gathering","depart"),("departed","return")] {
            s["phase"] = json!(phase);
            assert_eq!(allowed(&s, &history), ["cash","online",next]);
        }
        s["phase"] = json!("returned");
        assert_eq!(allowed(&s,&history),["cash","online"]);
        s["cash_due"] = json!(0);
        assert_eq!(allowed(&s,&history),["audit"]);
        s["phase"] = json!("audited");
        assert_eq!(allowed(&s,&history),["close"]);
    }
}

#[test]
fn replay_and_final_installment_must_preserve_balance() {
    let payment = json!({"id":EVENT,"action":"cash","expectedRevision":5,"amountMinor":45});
    let cmd = Command::parse(&payment).unwrap();
    assert_eq!(cmd.id, EVENT);
    assert!(cmd.replay(&json!({"action":"cash","revision":6,"amountMinor":45})));
    assert!(!cmd.replay(&json!({"action":"cash","revision":6,"amountMinor":46})));
    assert!(!cmd.replay(&json!({"action":"online","revision":6,"amountMinor":45})));
    let mut s = json!({"mode":"hybrid","phase":"returned","revision":5,"cash_due":46});
    let many = vec![json!({"action":"online","amountMinor":1}); 199];
    assert!(cmd.valid(&s, &many[..198]));
    assert!(!cmd.valid(&s, &many));
    s["cash_due"] = json!(45);
    assert!(cmd.valid(&s, &many));
    s["cash_due"] = json!(44);
    assert!(!cmd.valid(&s, &[]));
    s["cash_due"] = json!(45);
    s["revision"] = json!(6);
    assert!(!cmd.valid(&s, &[]));
}
