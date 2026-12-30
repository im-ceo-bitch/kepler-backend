// Shared by the Worker and native tests. Only retain a non-secret, path-safe
// provider identifier and the public delivery state. Never persist a reply body.
use serde_json::Value;

pub struct Reply {
    pub status: u16,
    pub body: Value,
}
#[derive(Debug, PartialEq)]
pub struct Outcome {
    pub state: &'static str,
    pub id: String,
}
pub fn outcome(state: &'static str, id: String) -> Outcome {
    Outcome { state, id }
}
pub fn unknown() -> Outcome {
    outcome("unknown", String::new())
}
pub fn sms_id(value: &Value) -> Option<String> {
    let id = match value {
        Value::String(s) => s.parse::<u64>().ok()?,
        _ => value.as_u64()?,
    };
    (id > 0).then(|| id.to_string())
}
pub fn mail_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 160 && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'-'|b'_'))
}
pub fn sms_result(r: Reply) -> Outcome {
    let b = r.body;
    let id = sms_id(&b["data"]["id"]).or_else(||sms_id(&b["meta"]["sms_id"]))
        .or_else(||sms_id(&b["sms_id"])).unwrap_or_default();
    if (200..300).contains(&r.status) && b["success"]==true && !id.is_empty() {
        let state=match b["data"]["status"].as_str().unwrap_or_default() {
            "delivered"=>"delivered",
            "sent"|"pending"|"queued"|"processing"=>"accepted",
            "failed"|"rejected"|"undelivered"=>"failed",
            _=>"unknown",
        };
        return outcome(state,id);
    }
    // An ambiguous charge may still have a provider id for later GET.
    if b["meta"]["charged"]==true || b["charged"]==true || r.status==409 || b["error_code"]=="provider_outcome_unknown" {
        return outcome("unknown", id);
    }
    if b["meta"]["charged"]==false || b["charged"]==false || matches!(r.status,400|401|403|422|429) {
        return outcome("failed",id);
    }
    outcome("unknown",id)
}
pub fn email_result(r:Reply)->Outcome {
    if (200..300).contains(&r.status) {
        if let Some(id)=r.body["id"].as_str().filter(|id|mail_id(id)) {
            return outcome("accepted",id.to_owned());
        }
    }
    if matches!(r.status,400|401|403|422|429){outcome("failed",String::new())}else{unknown()}
}
pub fn terminal(channel:&str,id:&str,r:&Reply)->Option<&'static str>{
    if !(200..300).contains(&r.status) {return None;}
    let b=&r.body;
    match channel {
        "sms" if b["success"]==true && sms_id(&b["data"]["id"]).as_deref()==Some(id)=>match b["data"]["status"].as_str()? {
            "delivered"=>Some("delivered"),
            "failed"|"undelivered"|"rejected"=>Some("failed"),
            _=>None,
        },
        "email" if mail_id(id) && b["id"]==id=>match b["last_event"].as_str()?{
            "delivered"|"opened"|"clicked"=>Some("delivered"),
            "bounced"|"failed"|"complained"|"suppressed"=>Some("failed"),
            _=>None,
        },
        _=>None,
    }
}

fn usd(amount:i64)->String{
    format!("{}.{:02}",amount/100,amount%100)
}
pub fn balance(sale:&Value)->Option<String>{
    let total=sale["unit_minor"].as_i64()?.checked_mul(sale["party"].as_i64()?)?;
    let paid=sale["cash_paid"].as_i64()?;
    let reduction=sale["reductionMinor"].as_i64().unwrap_or(0);
    if total<=0 || !(0..=total).contains(&reduction) {return None;}
    let total=total-reduction;
    let due=sale["net_due"].as_i64().or_else(||sale["cash_due"].as_i64())?;
    if !(0..=total).contains(&paid) || due!=total-paid{return None;}
    Some(format!("Стоимость {} USD. Оплачено {} USD. Остаток {} USD.",usd(total),usd(paid),usd(total-paid)))
}
