// These tests compile the same parsers as the Worker without any HTTP client.
#[path = "../src/sale_delivery/content.rs"]
mod content;
use content::*;
use serde_json::json;

#[test]
fn amounts_require_integer_reconciliation() {
    let mut sale = json!({"unit_minor":150000,"party":3,"cash_paid":300005,"cash_due":149995});
    assert_eq!(balance(&sale).as_deref(),
        Some("Стоимость 4500.00 USD. Оплачено 3000.05 USD. Остаток 1499.95 USD."));
    for (paid, due) in [(300005,149996),(-1,450001),(450001,-1)] {
        sale["cash_paid"] = json!(paid);
        sale["cash_due"] = json!(due);
        assert!(balance(&sale).is_none());
    }
    sale["cash_paid"] = json!(450000);
    sale["cash_due"] = json!(0);
    assert!(balance(&sale).unwrap().ends_with("0.00 USD."));
    sale["unit_minor"] = json!(i64::MAX);
    assert!(balance(&sale).is_none());
}

#[test]
fn devsms_v1_ambiguous_outcome_preserves_probe_id() {
    let reply = Reply { status:502, body:json!({"success":false,"error_code":"provider_outcome_unknown",
        "meta":{"sms_id":125,"charged":true}}) };
    assert_eq!(sms_result(reply), outcome("unknown","125".into()));
    let rejected = Reply {status:403,body:json!({"success":false,"meta":{"charged":false}})};
    assert_eq!(sms_result(rejected).state,"failed");
    let empty = Reply {status:200,body:json!({"success":true,"data":{"status":"sent"}})};
    assert_eq!(sms_result(empty),unknown());
    let accepted = Reply {status:200,body:json!({"success":true,"data":{"status":"sent","id":125}})};
    assert_eq!(terminal("sms","125",&accepted),None);
    assert_eq!(sms_result(accepted),outcome("accepted","125".into()));
    let confirmed = Reply {status:200,body:json!({"success":true,"data":{"status":"delivered","id":"125"}})};
    assert_eq!(terminal("sms","126",&confirmed),None);
    assert_eq!(terminal("sms","125",&confirmed),Some("delivered"));
}

#[test]
fn resend_requires_exact_provider_id() {
    for id in ["", "..", "../a", "https://example.invalid", "k?credential", "a/b", "a#b"] {
        let body=json!({"id":id,"last_event":"delivered"});
        assert_eq!(terminal("email",id,&Reply{status:200,body:body.clone()}),None);
        assert_eq!(email_result(Reply{status:200,body}),unknown());
    }
    let accepted = Reply {status:200,body:json!({"id":"email-1"})};
    assert_eq!(email_result(accepted),outcome("accepted","email-1".into()));
    for (event,expected) in [("delivered",Some("delivered")),("sent",None),("bounced",Some("failed")),
                             ("delivery_delayed",None),("failed",Some("failed")),("other",None)] {
        let r=Reply{status:200,body:json!({"id":"email-1","last_event":event})};
        assert_eq!(terminal("email","email-1",&r),expected);
        assert_eq!(terminal("email","email-2",&r),None);
    }
    assert_eq!(email_result(Reply{status:503,body:json!({"id":"email-1"})}),unknown());
}
