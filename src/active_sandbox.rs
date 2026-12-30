//! A sale rehearsal uses personal Business authentication, but it has no path
//! to the real inventory, financial journal, documents or delivery providers.
//! The command content is closed: no arbitrary text or client-supplied PII.
use crate::active_sale_payment_projection::{t, uuid};
use serde_json::{json, Value};

#[cfg(target_arch = "wasm32")]
mod http;
#[cfg(target_arch = "wasm32")]
pub(crate) use http::{create, get, mutate};

pub(crate) const PREFIX: &str = "f17e5a1e-";

fn number(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or(-1)
}

fn create_input(body: &Value) -> Option<(String, &str, i64)> {
    let id = t(body, "id").to_ascii_lowercase();
    let mode = t(body, "mode");
    let party = number(body, "party");
    (body.as_object()?.len() == 3
        && uuid(&id)
        && id.starts_with(PREFIX)
        && matches!(mode, "manual" | "hybrid" | "iumrah")
        && (1..=20).contains(&party))
        .then_some((id, mode, party))
}

struct Command<'a> {
    id: String,
    expected: i64,
    action: &'a str,
    amount: Option<i64>,
    slot: Option<i64>,
}

impl<'a> Command<'a> {
    fn parse(body: &'a Value) -> Option<Self> {
        let id = t(body, "id").to_ascii_lowercase();
        let expected = number(body, "expectedRevision");
        let action = t(body, "action");
        let (amount, slot) = match action {
            "verify" => (None, Some(body["slot"].as_i64().filter(|s| (1..=20).contains(s))?)),
            "cash" | "online" => (Some(body["amountMinor"].as_i64().filter(|n| *n > 0)?), None),
            "contact" | "cancel" | "reserve" | "direct" | "order" | "confirm" | "pay"
            | "reconcile" | "documents" | "gather" | "depart" | "return" | "audit" | "close" => (None, None),
            _ => return None,
        };
        (uuid(&id) && (1..=9_007_199_254_740_990).contains(&expected)
            && body.as_object()?.len() == 3 + usize::from(amount.is_some() || slot.is_some()))
            .then_some(Self { id, expected, action, amount, slot })
    }

    // The receipt query is scoped to the command UUID in this specific sale.
    fn replay(&self, event: &Value) -> bool {
        event["revision"] == self.expected + 1
            && event["action"] == self.action
            && event["slot"] == json!(self.slot)
            && event["amountMinor"] == json!(self.amount)
    }

    fn valid(&self, row: &Value, history: &[Value]) -> bool {
        row["revision"] == self.expected && allowed(row, history).contains(&self.action)
            && self.slot.is_none_or(|slot| slot <= number(row, "party") && verification(history, slot).is_none())
            && self.amount.is_none_or(|n| {
                // Keep the journal bounded and leave the final installment
                // available to clear the outstanding amount.
                let count = history.iter().filter(|e| e["amountMinor"].is_i64()).count();
                let due = number(row, "cash_due");
                n <= due && (count < 199 || (count == 199 && n == due))
            })
    }
}

fn verification(history: &[Value], slot: i64) -> Option<i64> {
    history.iter().find(|e| e["action"] == "verify" && e["slot"] == slot)?.get("at")?.as_i64()
}

fn allowed(row: &Value, history: &[Value]) -> Vec<&'static str> {
    let mut actions = Vec::new();
    let phase = t(row, "phase");
    let due = number(row, "cash_due");
    if matches!(phase, "reserved" | "documents" | "gathering" | "departed" | "returned") && due > 0 {
        actions.extend(["cash", "online"]);
    }
    match phase {
        "draft" => {
            actions.push(if row["has_contact"] != 1 {
                "contact"
            } else if (1..=number(row, "party")).any(|slot| verification(history, slot).is_none()) {
                "verify"
            } else {
                "reserve"
            });
            actions.push("cancel");
        }
        "reserved" if number(row, "cash_paid") > 0 => {
            let route: &[&'static str] = match t(row, "mode") {
                "manual" => &["direct", "documents"],
                "hybrid" => &["direct", "order", "confirm", "pay", "reconcile", "documents"],
                "iumrah" => &["order", "confirm", "pay", "reconcile", "documents"],
                _ => &[],
            };
            if let Some(step) = route.iter().copied().find(|step| !history.iter().any(|e| e["action"] == *step)) {
                actions.push(step);
            }
        }
        "documents" => actions.push("gather"),
        "gathering" => actions.push("depart"),
        "departed" => actions.push("return"),
        "returned" if due == 0 => actions.push("audit"),
        "audited" if due == 0 => actions.push("close"),
        _ => {}
    }
    actions
}

fn contact() -> Value {
    // Fictional telephone range, reserved email suffix and no messaging consent.
    json!({"name":"Aziz Karimov","phone":"+12025550101","backupPhone":"+12025550102",
           "email":"aziz@example.invalid","channels":[],"notificationConsent":false})
}

pub(crate) fn passenger_name(slot: i64) -> (&'static str, &'static str) {
    const NAMES: [&str; 20] = [
        "Aziz", "Dilnoza", "Jasur", "Madina", "Timur", "Zarina", "Akmal", "Umida",
        "Sardor", "Malika", "Islom", "Shahnoza", "Rustam", "Nargiza", "Olim", "Sevara",
        "Davron", "Laylo", "Anvar", "Farida",
    ];
    let first = NAMES.get((slot - 1) as usize).copied().unwrap_or("Guest");
    (first, if slot % 2 == 0 { "Karimova" } else { "Karimov" })
}

fn detail(row: &Value, history: &[Value], sale: Value) -> Value {
    let party = number(row, "party");
    let platform = match t(row, "mode") {
        "hybrid" => 21_000,
        "iumrah" => 100_000,
        _ => 0,
    } * party;
    let direct = 100_000 * party - platform;
    let fee = platform / 100;
    let expense = direct + platform + fee;
    let travelers: Vec<Value> = (1..=party).map(|slot| {
        let verified = verification(history, slot);
        let (first, last) = passenger_name(slot);
        json!({"slot":slot,"verifiedAt":verified,"hasDocument":false,
          "fields":{"firstName":first,"lastName":last,"passport":format!("TEST{slot:05}"),
          "nationality":"UZB","sex":if slot%2==0 {"F"} else {"M"},
          "birth":format!("1990-03-{slot:02}"),"expiry":"2045-10-01","verified":verified.is_some()}})
    }).collect();
    json!({
        "ok":true,"sale":sale,"contact":(row["has_contact"]==1).then(contact),"travelers":travelers,
        "sandbox":{
            "mode":row["mode"],"phase":row["phase"],"contact":contact(),
            "allowed":allowed(row,history),"history":history,
            "cashMinor":row["cash_minor"],"onlineMinor":row["online_minor"],
            "directMinor":direct,"platformMinor":platform,"feeMinor":fee,
            "expenseMinor":expense,"profitMinor":party*150_000-expense
        }
    })
}

#[cfg(test)]
mod tests;
