use super::*;

const A: &str = "00000000-0000-4000-8000-000000000001";
const B: &str = "00000000-0000-4000-8000-000000000002";
const FLIGHT: &str = "00000000-0000-4000-8000-000000000003";
const HOTEL: &str = "00000000-0000-4000-8000-000000000004";
const AIRLINE: &str = "00000000-0000-4000-8000-000000000005";

fn members() -> Vec<Value> {
    vec![
        json!({"id":"owner","role":"owner","token":"primary","cashier":false,"guide":false}),
        json!({"id":"staff","role":"operator","token":"invite:2","cashier":false,"guide":false}),
    ]
}

fn departure() -> Value {
    json!({"startDay":21000,"endDay":21014,"capacity":50})
}

fn command() -> Value {
    json!({"expectedRevision":0,"planRevision":1,"mode":"hybrid","budgetMinor":75342,"currency":"USD",
        "groups":[{"id":A,"name":"Первая","seats":30},{"id":B,"name":"Вторая","seats":20}],
        "tasks":[{"id":FLIGHT,"title":"Билеты","component":"flight","route":"manual","dueDay":20998,"serviceDay":21000,
            "assigneeID":"staff","memberToken":"invite:2","status":"todo","assignmentValid":true,"groupID":A},
            {"id":HOTEL,"title":"Отель","component":"hotel","route":"iumrah","dueDay":20990,"serviceDay":21005,
            "assigneeID":"owner","memberToken":"primary","status":"doing","groupID":B}]})
}

fn validate(body: &Value) -> Check<Value> {
    normalize(body, &departure(), &Value::Null, &members(), &[])
}

#[test]
fn manager_and_staff_have_distinct_projections() {
    let mut book = validate(&command()).unwrap();
    assert!(book["tasks"][0].get("assignmentValid").is_none());
    book["tasks"][0]["confidential"] = json!("secret");
    book["tasks"][0]["contractID"] = json!(AIRLINE);
    let (groups, tasks) = project(&book, "staff", "invite:2", false, &[]);
    assert_eq!(groups, vec![book["groups"][0].clone()]);
    assert_eq!(tasks.len(), 1);
    let task = &tasks[0];
    assert_eq!(task["assigneeID"], "staff");
    assert_eq!(task["assignmentValid"], true);
    for key in ["tariff", "contractID", "memberToken", "confidential"] {
        assert!(task.get(key).is_none())
    }
    assert_eq!(
        project(&book, "staff", "invite:4", false, &[]),
        (vec![], vec![])
    );
    let (groups, tasks) = project(&book, "owner", "primary", true, &members()[..1]);
    assert_eq!(groups.len(), 2);
    assert_eq!(tasks[0]["assignmentValid"], false);
    assert_eq!(tasks[1]["assignmentValid"], true);
    assert_eq!(tasks[0]["contractID"], AIRLINE);
}

#[test]
fn enforce_groups_with_unique_ids_names_and_exact_capacity() {
    for (key, val, error) in [
        ("id", json!(A), "DUPLICATE_GROUP"),
        ("name", json!("ПЕРВАЯ"), "DUPLICATE_GROUP_NAME"),
        ("name", json!(" Вторая"), "INVALID_GROUP_NAME"),
        ("seats", json!(0), "INVALID_GROUP_SEATS"),
        ("seats", json!(19), "GROUP_CAPACITY"),
        ("seats", json!(21), "GROUP_CAPACITY"),
    ] {
        let mut body = command();
        body["groups"][1][key] = val;
        assert_eq!(validate(&body), Err(error));
    }
}

#[test]
fn route_integrity_currency_and_exact_minor_amounts() {
    for (key, val, error) in [
        ("budgetMinor", json!(0.2), "INVALID_BUDGET"),
        ("budgetMinor", json!(-1), "INVALID_BUDGET"),
        (
            "budgetMinor",
            json!(1_000_000_000_000_000_i64),
            "INVALID_BUDGET",
        ),
        ("currency", json!("RUB"), "INVALID_CURRENCY"),
        ("mode", json!("manual"), "ROUTE_MODE_MISMATCH"),
        ("tasks", json!([]), "INVALID_TASKS"),
        ("untrusted", json!(true), "INVALID_DEPARTURE_FIELDS"),
    ] {
        let mut body = command();
        body[key] = val;
        assert_eq!(validate(&body), Err(error));
    }
    for mode in ["manual", "iumrah"] {
        let mut body = command();
        body["mode"] = json!(mode);
        body["budgetMinor"] = json!(999_999_999_999_999_i64);
        for t in body["tasks"].as_array_mut().unwrap() {
            t["route"] = json!(mode)
        }
        assert!(validate(&body).is_ok());
    }
}

#[test]
fn task_boundaries_and_membership_are_enforced() {
    for (key, val, error) in [
        ("id", json!(HOTEL), "DUPLICATE_TASK"),
        ("id", json!("bad"), "INVALID_TASK"),
        ("title", json!("new\nline"), "INVALID_TASK_TITLE"),
        ("groupID", json!(HOTEL), "UNKNOWN_GROUP"),
        ("serviceDay", json!(20999), "INVALID_SERVICE_DAY"),
        ("serviceDay", json!(21015), "INVALID_SERVICE_DAY"),
        ("dueDay", json!(20269), "INVALID_DEADLINE"),
        ("dueDay", json!(21001), "INVALID_DEADLINE"),
        ("status", json!("paid"), "INVALID_TASK_STATUS"),
        ("route", json!("hybrid"), "INVALID_ROUTE"),
        ("component", json!("air"), "INVALID_COMPONENT"),
        ("assigneeID", json!("other"), "MEMBER_CHANGED"),
        ("memberToken", json!("invite:1"), "MEMBER_CHANGED"),
    ] {
        let mut body = command();
        body["tasks"][0][key] = val;
        assert_eq!(validate(&body), Err(error));
    }
    let mut body = command();
    body["tasks"][0]["dueDay"] = json!(20270);
    body["tasks"][0]["serviceDay"] = json!(21014);
    assert!(validate(&body).is_ok());
}

#[test]
fn restricted_staff_may_work_only_in_their_scope() {
    for (capability, component) in [("guide", "guide"), ("cashier", "cash")] {
        let mut body = command();
        let mut people = members();
        people[1]["role"] = json!("viewer");
        people[1][capability] = json!(true);
        let check = |body: &Value| normalize(body, &departure(), &Value::Null, &people, &[]);
        assert_eq!(check(&body), Err("MEMBER_CHANGED"));
        body["tasks"][0]["component"] = json!(component);
        assert!(check(&body).is_ok());
    }
}

#[test]
fn only_trusted_rate_snapshots_may_be_reused() {
    let mut body = command();
    let task = &mut body["tasks"][0];
    task["contractID"] = json!(AIRLINE);
    task["contractRevision"] = json!(5);
    task["partnerRevision"] = json!(3);
    task["tariff"] = json!({"tariffMinor":1});
    let trusted = json!({"id":AIRLINE,"revision":5,"partnerRevision":3,"component":"flight","tariffMinor":50000,
                    "startDay":21000,"endDay":21014});
    let save = |body: &Value, old: &Value, rates: &[Value]| {
        normalize(body, &departure(), old, &members(), rates)
    };
    assert_eq!(save(&body, &Value::Null, &[]), Err("RATE_CHANGED"));
    let saved = save(&body, &Value::Null, std::slice::from_ref(&trusted)).unwrap();
    assert_eq!(saved["tasks"][0]["tariff"], trusted);
    assert_eq!(save(&body, &saved, &[]).unwrap(), saved);
    for (key, val) in [
        ("id", json!(A)),
        ("serviceDay", json!(21001)),
        ("component", json!("transfer")),
        ("partnerRevision", json!(4)),
        ("contractRevision", json!(6)),
    ] {
        let mut copy = body.clone();
        copy["tasks"][0][key] = val;
        assert_eq!(save(&copy, &saved, &[]), Err("RATE_CHANGED"));
    }
    for (key, val, error) in [
        ("component", json!("visa"), "RATE_COMPONENT"),
        ("startDay", json!(21001), "RATE_DATES"),
        ("endDay", json!(20999), "RATE_DATES"),
    ] {
        let mut rate = trusted.clone();
        rate[key] = val;
        assert_eq!(save(&body, &Value::Null, &[rate]), Err(error));
    }
    body["tasks"][0]["route"] = json!("iumrah");
    assert_eq!(save(&body, &saved, &[]), Err("INVALID_RATE_ROUTE"));
}

#[test]
fn signed_rates_require_the_precise_edition_and_never_leak_to_staff() {
    let mut body = command();
    let task = &mut body["tasks"][0];
    let digest = "a3".repeat(32);
    task["contractID"] = json!(AIRLINE);
    task["contractRevision"] = json!(2);
    task["partnerRevision"] = json!(1);
    task["tariff"] = json!({"tariffMinor":1,"editionDigest":digest});
    let first = json!({"id":AIRLINE,"revision":2,"partnerRevision":1,"component":"flight",
        "startDay":21000,"endDay":21014,"tariffMinor":15000,"supplierOrg":"company",
        "editionDigest":digest});
    let save = |body: &Value, old: &Value, rate: &Value| {
        normalize(
            body,
            &departure(),
            old,
            &members(),
            std::slice::from_ref(rate),
        )
    };
    assert_eq!(save(&body, &Value::Null, &first), Err("RATE_CHANGED"));
    for invalid in [
        json!("A3".repeat(32)),
        json!(34),
        json!("gg".repeat(32)),
        json!("a3"),
    ] {
        body["tasks"][0]["editionDigest"] = invalid;
        assert_eq!(save(&body, &Value::Null, &first), Err("INVALID_RATE"));
    }
    body["tasks"][0]["editionDigest"] = json!(digest);
    let old = save(&body, &Value::Null, &first).unwrap();
    assert_eq!(old["tasks"][0]["tariff"], first);
    let (_, staff) = project(&old, "staff", "invite:2", false, &[]);
    assert_eq!(staff.len(), 1);
    for key in [
        "tariff",
        "editionDigest",
        "contractID",
        "supplierOrg",
        "importID",
    ] {
        assert!(staff[0].get(key).is_none());
    }
    let mut next = first.clone();
    next["revision"] = json!(3);
    next["editionDigest"] = json!("f4".repeat(32));
    next["tariffMinor"] = json!(17000);
    assert_eq!(save(&body, &old, &next).unwrap(), old);
    for (key, value) in [
        ("id", json!(A)),
        ("groupID", json!(B)),
        ("serviceDay", json!(21001)),
        ("editionDigest", Value::Null),
        ("contractRevision", json!(3)),
    ] {
        let mut updated = body.clone();
        updated["tasks"][0][key] = value;
        assert_eq!(save(&updated, &old, &next), Err("RATE_CHANGED"));
    }
    body["tasks"][0]["contractRevision"] = json!(3);
    body["tasks"][0]["editionDigest"] = next["editionDigest"].clone();
    let renewed = save(&body, &old, &next).unwrap();
    assert_eq!(renewed["tasks"][0]["tariff"], next);
    let mut orphan = command();
    orphan["tasks"][1]["editionDigest"] = json!(digest);
    assert_eq!(validate(&orphan), Err("INCOMPLETE_RATE"));
}
