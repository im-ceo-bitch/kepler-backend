//! Manual, hybrid and managed departure milestones, independent of the ledger.
//! A command can attest an operational milestone or record a liability. It
//! cannot take payment, create a refund, clear a cash count or edit a sale.
use crate::{
    active_sale_http::{output, t},
    active_sale_payment_projection::uuid,
    business_http::{fail, query},
};
use futures_util::StreamExt;
use kepler_identity::sha256_hex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use worker::{D1Database, Env, Method, Request, Response, Result};

const SCOPE: &str = include_str!("departure_close/scope.sql");
const READ: &str = include_str!("departure_close/read.sql");
const POST: &str = include_str!("departure_close/post.sql");
const MAX_BYTES: usize = 4096;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Command {
    id: String,
    action: String,
    revision: i64,
    stamp: String,
    note: String,
    amount_minor: Option<i64>,
    reference: Option<String>,
}
impl Command {
    fn valid(&self) -> bool {
        if !uuid(&self.id)
            || self.revision < 0
            || self.stamp.len() != 64
            || !self
                .stamp
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || self.note.trim() != self.note
            || !(3..=160).contains(&self.note.chars().count())
            || self.note.chars().any(char::is_control)
        {
            return false;
        }
        let reference = self.reference.as_deref();
        match self.action.as_str() {
            "gather" | "regroup" | "depart" | "return" | "close" | "reopen" => {
                self.amount_minor.is_none() && reference.is_none()
            }
            "resolve" => self.amount_minor.is_none() && reference.is_some_and(uuid),
            "dispute" | "refundDue" => {
                matches!(self.amount_minor, Some(1..=500_000_000)) && reference.is_none_or(uuid)
            }
            _ => false,
        }
    }
    fn needs_owner(&self) -> bool {
        !matches!(self.action.as_str(), "gather" | "depart" | "return")
    }
    fn allowed(&self, s: &Value) -> bool {
        let phase = t(s, "phase");
        match self.action.as_str() {
            "dispute" | "refundDue" | "resolve" => phase != "closed",
            // Correct assignments while preserving the original supplier orders.
            "regroup" => s["mode"] == "iumrah" && phase == "gathering",
            _ => {
                matches!(
                    (phase, self.action.as_str()),
                    ("planned", "gather")
                        | ("gathering", "depart")
                        | ("departed", "return")
                        | ("returned", "close")
                        | ("closed", "reopen")
                ) && s["blockers"].as_array().is_some_and(Vec::is_empty)
            }
        }
    }
}

fn blockers(row: &Value, f: &Value) -> Vec<&'static str> {
    let mut stops = Vec::new();
    let mut check = |blocked, code| {
        if blocked {
            stops.push(code)
        }
    };
    let phase = t(row, "phase");
    let people = &row["people"];
    if matches!(phase, "planned" | "gathering") {
        check(*people == 0, "EMPTY");
        check(row["stale"] != 0, "STALE");
        // The original schema locks non-manual plans at gathering. A managed
        // group must also have real supplier evidence and valid individual
        // documents before it enters that phase.
        if phase == "planned" && row["mode"] == "hybrid" {
            check(row["tasksFinished"] != 1, "TASKS");
            check(row["unassigned"] != 0 || row["missingGuide"] != 0, "TEAM");
            check(row["missingService"] != 0, "SERVICES");
            check(
                row["assigned"] != *people || row["travelers"] != *people,
                "ASSIGN",
            );
        }
    }
    let due = |key: &str| {
        row["today"]
            .as_i64()
            .zip(row[key].as_i64())
            .is_some_and(|(now, day)| now >= day)
    };
    let managed = row["mode"] == "iumrah";
    match phase {
        "gathering" | "planned" if phase == "gathering" || managed => {
            if phase == "gathering" {
                check(!due("startDay"), "DATE");
            }
            check(
                row["assigned"] != *people || row["travelers"] != *people,
                "ASSIGN",
            );
            check(row["verified"] != *people, "VERIFY");
            if phase == "gathering" {
                check(row["present"] != *people, "ATTEND");
            }
            check(row["issues"] != 0, "INCIDENT");
            check(row["tickets"] != *people, "TICKET");
            check(row["vouchers"] != *people, "VOUCHER");
            check(row["visas"] != *people, "VISA");
            check(row["scheduled"] != row["groups"], "SCHEDULE");
            check(row["openTasks"] != 0, "TASKS");
            check(
                row["openOrders"] == 1 || (managed && row["managedReady"] != 1),
                "SUPPLY",
            );
            check(row["unassigned"] != 0 || row["missingGuide"] != 0, "TEAM");
            check(row["missingService"] != 0, "SERVICES");
        }
        "departed" => {
            check(!due("endDay"), "DATE");
            check(row["issues"] != 0, "INCIDENT");
        }
        "returned" if row["owner"] != 1 => check(true, "OWNER_ONLY"),
        "returned" => {
            check(row["stale"] != 0, "STALE");
            check(row["openTasks"] != 0, "TASKS");
            check(row["openOrders"] == 1, "SUPPLY");
            check(row["issues"] != 0, "INCIDENT");
            check(row["openPayments"] == 1, "PAY");
            check(f["pendingCash"] != 0, "CASH");
            check(f["dueMinor"] != 0, "DEBT");
            check(f["openInvoices"] != 0, "INVOICE");
            check(f["uncounted"] != 0, "UNCOUNTED");
            check(
                !f["issues"].as_array().is_some_and(Vec::is_empty),
                "OPEN_ISSUE",
            );
            check(f["review"] != 0, "REVIEW");
            check(f["reconcile"] != 0 || f["sales"] == 0, "RECONCILE");
        }
        _ => {}
    }
    stops
}

fn report(row: &Value) -> Option<Value> {
    let owner = row["owner"] == 1;
    let mut f = Value::Null;
    if owner {
        f = serde_json::from_str(t(row, "financial")).ok()?;
        let paid = f["paidMinor"].as_i64()?;
        let expense = f["expenseMinor"].as_i64()?;
        let payable = f["payableMinor"].as_i64()?;
        f["profitMinor"] = json!(paid.checked_sub(expense)?.checked_sub(payable)?);
        for key in ["issues", "debts", "invoices", "saleIDs"] {
            f[key].as_array()?;
        }
    }
    let history: Value = serde_json::from_str(t(row, "history")).ok()?;
    let reasons = blockers(row, &f);
    if owner {
        for key in ["review", "reconcile"] {
            f[key] = json!(f[key] != 0);
        }
    }
    let mut view = json!({
      "ok":true, "isOwner":owner,"stamp":sha256_hex(t(row,"witness")),
      "financial":f,"history":history,"blockers":reasons
    });
    // Explicit projection prevents leaking the authorization witness, the
    // receipt fingerprint, the source clocks or another employee's records.
    for key in [
        "org",
        "uid",
        "id",
        "name",
        "mode",
        "revision",
        "phase",
        "startDay",
        "endDay",
        "people",
        "verified",
        "assigned",
        "present",
        "issues",
        "tickets",
        "vouchers",
        "visas",
        "openTasks",
        "unassigned",
        "groups",
        "scheduled",
    ] {
        view[key] = row[key].clone();
    }
    Some(view)
}

struct Scope<'a> {
    db: &'a D1Database,
    env: &'a Env,
    hash: &'a str,
    device: &'a str,
    org: &'a str,
    dep: &'a str,
}
impl Scope<'_> {
    // A saved encrypted record can contain just a draft. Count usable meeting
    // instructions without returning locations, names or contact details.
    async fn check_meetings(&self, row: &mut Value) {
        let schedules = serde_json::from_str::<Vec<Value>>(t(row, "meetings")).unwrap_or_default();
        let mut ready = 0;
        for info in schedules {
            let aad = format!(
                "journey:v1:{}:{}:group:{}",
                self.org,
                self.dep,
                t(&info, "id")
            );
            let Some(raw) =
                crate::active_sale_crypto::open(self.env, &aad, t(&info, "details")).await
            else {
                continue;
            };
            let Ok(v) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            let timed = v["meetingAt"]
                .as_i64()
                .zip(row["startDay"].as_i64())
                .is_some_and(|(time, day)| time > 0 && ((time + 10800) / 86400 - day).abs() <= 1);
            if timed
                && ["meeting", "program", "bus"]
                    .iter()
                    .all(|key| !t(&v, key).trim().is_empty())
            {
                ready += 1;
            }
        }
        row["scheduled"] = json!(ready);
    }

    async fn read(&self, id: &str) -> Result<Option<Value>> {
        let sql = format!("WITH a AS MATERIALIZED ({SCOPE}) {READ}");
        query(
            self.db,
            &sql,
            &[self.hash, self.device, self.org, self.dep, id],
        )?
        .first(None)
        .await
    }
    async fn apply(&self, cmd: Option<Command>) -> Result<Response> {
        let id = cmd.as_ref().map_or("", |c| c.id.as_str());
        let Some(mut row) = self.read(id).await? else {
            return forbidden();
        };
        if row["bookRevision"].is_null() || row["startDay"].is_null() || row["endDay"].is_null() {
            return fail(409, "DEPARTURE_PLAN_REQUIRED");
        }
        if !(row["mode"] == "manual"
            || (row["mode"] == "hybrid" && row["mixedRoutes"] == 1)
            || (row["mode"] == "iumrah" && row["managedRoutes"] == 1))
        {
            return fail(409, "DEPARTURE_MODE_UNAVAILABLE");
        }
        self.check_meetings(&mut row).await;
        let Some(view) = report(&row) else {
            return unavailable();
        };
        let Some(c) = cmd.as_ref() else {
            return output(view);
        };
        if c.needs_owner() && row["owner"] != 1 {
            return forbidden();
        }
        let hash = sha256_hex(&json!(c).to_string());
        if !row["prior"].is_null() {
            return if row["prior"] == hash {
                output(view)
            } else {
                conflict()
            };
        }
        if view["stamp"] != c.stamp || view["revision"] != c.revision || !c.allowed(&view) {
            return conflict();
        }
        let money = |k: &str| {
            if c.action == "close" {
                view["financial"][k].to_string()
            } else {
                String::new()
            }
        };
        let sql = format!("WITH a AS MATERIALIZED ({SCOPE}) {POST}");
        query(
            self.db,
            &sql,
            &[
                self.hash,
                self.device,
                self.org,
                self.dep,
                t(&row, "witness"),
                id,
                &c.action,
                &c.note,
                &c.amount_minor.map(|v| v.to_string()).unwrap_or_default(),
                c.reference.as_deref().unwrap_or(""),
                &hash,
                &money("paidMinor"),
                &money("expenseMinor"),
                &money("profitMinor"),
            ],
        )?
        .first::<Value>(None)
        .await?;
        // Fresh authorization on reply. Concurrent identical retries can
        // safely read a newer revision without re-posting the command.
        let Some(mut next) = self.read(id).await? else {
            return forbidden();
        };
        if next["prior"] != hash {
            return conflict();
        }
        self.check_meetings(&mut next).await;
        match report(&next) {
            Some(data) => output(data),
            None => unavailable(),
        }
    }
}
fn forbidden() -> Result<Response> {
    fail(403, "DEPARTURE_CLOSE_FORBIDDEN")
}
fn conflict() -> Result<Response> {
    fail(409, "DEPARTURE_CLOSE_CHANGED")
}
fn unavailable() -> Result<Response> {
    fail(503, "DEPARTURE_CLOSE_UNAVAILABLE")
}

pub async fn dispatch(
    db: &D1Database,
    env: &Env,
    h: &str,
    d: &str,
    org: &str,
    rest: &[&str],
    mut req: Request,
) -> Result<Response> {
    let [raw] = rest else {
        return fail(404, "NOT_FOUND");
    };
    if !uuid(&raw.to_ascii_lowercase()) {
        return fail(404, "NOT_FOUND");
    }
    let dep = raw.to_ascii_uppercase();
    let scope = Scope {
        db,
        env,
        hash: h,
        device: d,
        org,
        dep: &dep,
    };
    match req.method() {
        Method::Get => scope.apply(None).await,
        Method::Post => {
            let mut body = Vec::new();
            let Ok(mut chunks) = req.stream() else {
                return fail(400, "INVALID_JSON");
            };
            while let Some(chunk) = chunks.next().await {
                let piece = chunk?;
                if piece.len() > MAX_BYTES.saturating_sub(body.len()) {
                    return fail(413, "TOO_LARGE");
                }
                body.extend_from_slice(&piece);
            }
            match serde_json::from_slice::<Command>(&body) {
                Ok(c) if c.valid() => scope.apply(Some(c)).await,
                _ => fail(422, "INVALID_DEPARTURE_ACTION"),
            }
        }
        _ => fail(404, "NOT_FOUND"),
    }
}
