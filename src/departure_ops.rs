//! One revisioned operating plan per dated copy of a product. Neither the
//! route nor a completed work item issues an order or moves funds.
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[cfg(target_arch = "wasm32")]
mod http;
#[cfg(target_arch = "wasm32")]
pub use http::dispatch;

type Check<T> = std::result::Result<T, &'static str>;
const MAX_BYTES: usize = 262_144;
fn s<'a>(row: &'a Value, field: &str) -> &'a str {
    row[field].as_str().unwrap_or("")
}
fn number(v: &Value, min: i64, max: i64) -> Option<i64> {
    v.as_i64().filter(|n| (min..=max).contains(n))
}
fn uuid(raw: &str) -> Option<String> {
    if raw.len() != 36 || raw == "00000000-0000-0000-0000-000000000000" {
        return None;
    }
    raw.bytes()
        .enumerate()
        .all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
        .then(|| raw.to_ascii_lowercase())
}
fn fields(v: &Value, keys: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|m| m.keys().all(|k| keys.contains(&k.as_str())))
}
fn label(v: &str, limit: usize) -> Option<&str> {
    let value = v.trim();
    (!value.is_empty()
        && v == value
        && value.chars().count() <= limit
        && !value.chars().any(char::is_control))
    .then_some(value)
}
fn valid_status(v: &str) -> bool {
    matches!(v, "todo" | "doing" | "done")
}
fn allowed(member: &Value, task: &Value) -> bool {
    member["id"] == task["assigneeID"]
        && member["token"] == task["memberToken"]
        && if let Some(duties) = member.get("duties") {
            duties.as_array().is_some_and(|items| items.iter().any(|duty| {
                match s(task, "component") {
                    "guide" => duty == "guide",
                    "cash" => duty == "cashier",
                    _ => duty == "sales" || duty == "booking",
                }
            }))
        } else {
            matches!(s(member, "role"), "owner" | "admin" | "operator")
            || (member["guide"] == true && task["component"] == "guide")
            || (member["cashier"] == true && task["component"] == "cash")
        }
}

// A server snapshot can be retained on the same service/date, never supplied
// by the client nor copied to a different departure, even with identical IDs.
fn tariff(task: &Value, contracts: &[Value], original: &[Value]) -> Check<Option<Value>> {
    if task["contractID"].is_null() {
        if !task["contractRevision"].is_null()
            || !task["partnerRevision"].is_null()
            || !task["editionDigest"].is_null()
        {
            return Err("INCOMPLETE_RATE");
        }
        return Ok(None);
    }
    let id = uuid(s(task, "contractID")).ok_or("INVALID_RATE")?;
    let rev = number(&task["contractRevision"], 1, 1_000_000_000).ok_or("INVALID_RATE")?;
    let partner = number(&task["partnerRevision"], 1, 1_000_000_000).ok_or("INVALID_RATE")?;
    if task["route"] != "manual" || matches!(s(task, "component"), "cash" | "sales") {
        return Err("INVALID_RATE_ROUTE");
    }
    // An import and a signed edition have separate identities. Even a UUID
    // collision or a forged nested "tariff" cannot upgrade a private quote.
    let digest = &task["editionDigest"];
    if !digest.is_null()
        && !digest.as_str().is_some_and(|d| {
            d.len() == 64
                && d.bytes()
                    .all(|v| v.is_ascii_digit() || (b'a'..=b'f').contains(&v))
        })
    {
        return Err("INVALID_RATE");
    }
    let matching = |c: &Value| {
        c["id"] == id
            && c["revision"] == rev
            && c["partnerRevision"] == partner
            && c["editionDigest"] == *digest
    };
    let old = original.iter().find(|t| {
        t["id"] == task["id"]
            && t["groupID"] == task["groupID"]
            && t["serviceDay"] == task["serviceDay"]
            && t["component"] == task["component"]
            && matching(&t["tariff"])
    });
    let rate = old
        .map(|t| &t["tariff"])
        .or_else(|| contracts.iter().find(|c| matching(c)))
        .ok_or("RATE_CHANGED")?;
    let day = task["serviceDay"].as_i64().ok_or("INVALID_SERVICE_DAY")?;
    if rate["component"] != "other" && rate["component"] != task["component"] {
        return Err("RATE_COMPONENT");
    }
    if rate["startDay"].as_i64().is_none_or(|d| d > day)
        || rate["endDay"].as_i64().is_none_or(|d| d < day)
    {
        return Err("RATE_DATES");
    }
    Ok(Some(rate.clone()))
}

fn normalize(
    body: &Value,
    plan: &Value,
    old: &Value,
    members: &[Value],
    contracts: &[Value],
) -> Check<Value> {
    if !fields(
        body,
        &[
            "expectedRevision",
            "planRevision",
            "mode",
            "budgetMinor",
            "currency",
            "groups",
            "tasks",
        ],
    ) {
        return Err("INVALID_DEPARTURE_FIELDS");
    }
    let capacity = number(&plan["capacity"], 1, 1_000).ok_or("PLAN_INCOMPLETE")?;
    let start = number(&plan["startDay"], 0, 100_000).ok_or("PLAN_INCOMPLETE")?;
    let end = number(&plan["endDay"], start, 100_000).ok_or("PLAN_INCOMPLETE")?;
    let budget = number(&body["budgetMinor"], 0, 999_999_999_999_999).ok_or("INVALID_BUDGET")?;
    let currency = s(body, "currency");
    if !matches!(currency, "USD" | "SAR" | "UZS" | "EUR") {
        return Err("INVALID_CURRENCY");
    }
    let mut groups = Vec::new();
    let mut group_ids = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut seats = 0;
    for group in body["groups"]
        .as_array()
        .filter(|a| (1..=50).contains(&a.len()))
        .ok_or("INVALID_GROUPS")?
    {
        if !fields(group, &["id", "name", "seats"]) {
            return Err("INVALID_GROUP");
        }
        let id = uuid(s(group, "id")).ok_or("INVALID_GROUP")?;
        if !group_ids.insert(id.clone()) {
            return Err("DUPLICATE_GROUP");
        }
        let name = label(s(group, "name"), 60).ok_or("INVALID_GROUP_NAME")?;
        if !names.insert(name.to_lowercase()) {
            return Err("DUPLICATE_GROUP_NAME");
        }
        let count = number(&group["seats"], 1, capacity).ok_or("INVALID_GROUP_SEATS")?;
        seats += count;
        groups.push(json!({"id":id,"name":name,"seats":count}));
    }
    if seats != capacity {
        return Err("GROUP_CAPACITY");
    }
    let mut tasks = Vec::new();
    let mut task_ids = BTreeSet::new();
    let mut manual = false;
    let mut platform = false;
    let original = old["tasks"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    for t in body["tasks"]
        .as_array()
        .filter(|a| (1..=100).contains(&a.len()))
        .ok_or("INVALID_TASKS")?
    {
        if !fields(
            t,
            &[
                "id",
                "title",
                "component",
                "route",
                "dueDay",
                "serviceDay",
                "status",
                "assigneeID",
                "memberToken",
                "groupID",
                "contractID",
                "contractRevision",
                "partnerRevision",
                "editionDigest",
                "assignmentValid",
                "tariff",
            ],
        ) {
            return Err("INVALID_TASK");
        }
        let id = uuid(s(t, "id")).ok_or("INVALID_TASK")?;
        if !task_ids.insert(id.clone()) {
            return Err("DUPLICATE_TASK");
        }
        let title = label(s(t, "title"), 100).ok_or("INVALID_TASK_TITLE")?;
        let component = s(t, "component");
        if !matches!(
            component,
            "flight"
                | "hotel"
                | "transfer"
                | "meal"
                | "guide"
                | "visa"
                | "ziyarat"
                | "other"
                | "sales"
                | "cash"
        ) {
            return Err("INVALID_COMPONENT");
        }
        let service = number(&t["serviceDay"], start, end).ok_or("INVALID_SERVICE_DAY")?;
        number(&t["dueDay"], (start - 730).max(0), service).ok_or("INVALID_DEADLINE")?;
        if !valid_status(s(t, "status")) {
            return Err("INVALID_TASK_STATUS");
        }
        match s(t, "route") {
            "manual" => manual = true,
            "iumrah" => platform = true,
            _ => return Err("INVALID_ROUTE"),
        }
        if !members.iter().any(|m| allowed(m, t)) {
            return Err("MEMBER_CHANGED");
        }
        let mut task = t.clone();
        task["id"] = json!(id);
        task["title"] = json!(title);
        if !t["groupID"].is_null() {
            let group = uuid(s(t, "groupID"))
                .filter(|key| group_ids.contains(key))
                .ok_or("UNKNOWN_GROUP")?;
            task["groupID"] = json!(group);
        }
        let snapshot = tariff(&task, contracts, original)?;
        if let Some(rate) = snapshot {
            task["contractID"] = rate["id"].clone();
            task["tariff"] = rate;
        } else if let Some(map) = task.as_object_mut() {
            map.remove("tariff");
        }
        if let Some(map) = task.as_object_mut() {
            map.remove("assignmentValid");
        }
        tasks.push(task);
    }
    let mode = match (manual, platform) {
        (true, true) => "hybrid",
        (false, true) => "iumrah",
        _ => "manual",
    };
    if body["mode"] != mode {
        return Err("ROUTE_MODE_MISMATCH");
    }
    let payload =
        json!({"groups":groups,"tasks":tasks,"mode":mode,"currency":currency,"budgetMinor":budget});
    if payload.to_string().len() > MAX_BYTES {
        return Err("PLAN_TOO_LARGE");
    }
    Ok(payload)
}

// The reduced projection is a whitelist, so future purchasing and contract
// fields cannot leak implicitly to a manager, guide or cashier.
fn project(
    book: &Value,
    actor: &str,
    token: &str,
    manager: bool,
    members: &[Value],
) -> (Vec<Value>, Vec<Value>) {
    let mut tasks = Vec::new();
    let mut assigned_groups = BTreeSet::new();
    for task in book["tasks"].as_array().into_iter().flatten() {
        if manager {
            let mut visible = task.clone();
            visible["assignmentValid"] = json!(members.iter().any(|m| allowed(m, task)));
            tasks.push(visible);
        } else if task["assigneeID"] == actor && task["memberToken"] == token {
            assigned_groups.insert(s(task, "groupID"));
            let mut visible = json!({"assignmentValid":true});
            for field in [
                "id",
                "title",
                "component",
                "route",
                "serviceDay",
                "dueDay",
                "status",
                "assigneeID",
                "groupID",
            ] {
                visible[field] = task[field].clone();
            }
            tasks.push(visible);
        }
    }
    let groups = book["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|g| manager || assigned_groups.contains(s(g, "id")))
        .cloned()
        .collect();
    (groups, tasks)
}

#[cfg(test)]
mod tests;
