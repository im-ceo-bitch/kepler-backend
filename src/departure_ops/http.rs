use super::*;
use crate::{
    active_sale_http::output,
    business_http::{fail, query},
};
use worker::{D1Database, Request, Response, Result};

const CALENDAR: &str = include_str!("summary.sql");
const MEMBERS: &str = include_str!("members.sql");
const CONTRACTS: &str = include_str!("contracts.sql");
const SAVE: &str = include_str!("save.sql");
const STATUS: &str = include_str!("status.sql");
const ACCESS:&str="SELECT uid AS actor,token,manager FROM kb_staff_departure WHERE hash=?1 AND device=?2 AND org=?3";

fn summary(row: &Value) -> Option<Value> {
    let start = number(&row["startDay"], 0, 100_000)?;
    number(&row["endDay"], start, 100_000)?;
    number(&row["capacity"], 1, 1000)?;
    uuid(s(row, "id"))?;
    let mut result = json!({});
    for field in [
        "id",
        "name",
        "productName",
        "startDay",
        "endDay",
        "capacity",
        "planRevision",
        "revision",
        "mode",
        "phase",
        "totalTasks",
        "doneTasks",
        "makkahNights",
        "madinahNights",
    ] {
        result[field] = row[field].clone();
    }
    for field in ["archived", "stale", "hasMeals", "hasZiyarat", "modeLocked"] {
        result[field] = json!(row[field] == 1);
    }
    Some(result)
}

struct Scope<'a> {
    db: &'a D1Database,
    hash: &'a str,
    device: &'a str,
    org: &'a str,
}
impl Scope<'_> {
    async fn access(&self) -> Result<Option<Value>> {
        query(self.db, ACCESS, &[self.hash, self.device, self.org])?
            .first::<Value>(None)
            .await
    }
    async fn list(&self) -> Result<Response> {
        let rows = query(self.db, CALENDAR, &[self.hash, self.device, self.org, ""])?
            .all()
            .await?
            .results::<Value>()?;
        let Some(actor) = self.access().await? else {
            return fail(403, "ACCESS_DENIED");
        };
        if rows.len() > 500 {
            return fail(409, "PLANNING_PAGE_REQUIRED");
        }
        if rows
            .iter()
            .any(|r| r["actor"] != actor["actor"] || r["token"] != actor["token"])
        {
            return fail(409, "MEMBER_CHANGED");
        }
        let items = rows.iter().filter_map(summary).collect::<Vec<_>>();
        output(json!({"ok":true,"canManage":actor["manager"]==1,"items":items}))
    }

    async fn row(&self, id: &str) -> Result<Option<Value>> {
        query(self.db, CALENDAR, &[self.hash, self.device, self.org, id])?
            .first::<Value>(None)
            .await
    }

    async fn absent(&self) -> Result<Response> {
        if self.access().await?.is_none() {
            fail(403, "ACCESS_DENIED")
        } else {
            fail(404, "DEPARTURE_NOT_FOUND")
        }
    }

    async fn directory(&self, plan: &Value) -> Result<(Vec<Value>, Vec<Value>)> {
        if plan["manager"] != 1 {
            return Ok((vec![], vec![]));
        }
        let mut members = query(self.db, MEMBERS, &[self.hash, self.device, self.org])?
            .all()
            .await?
            .results::<Value>()?;
        for m in &mut members {
            let name = s(m, "label")
                .chars()
                .filter(|c| !c.is_control())
                .take(140)
                .collect::<String>();
            m["label"] = if name.trim().is_empty() {
                json!(format!(
                    "Сотрудник · {}",
                    s(m, "id").chars().take(8).collect::<String>()
                ))
            } else {
                json!(name.trim())
            };
            m["cashier"] = json!(m["cashier"] == 1);
            m["guide"] = json!(m["guide"] == 1);
            m["manager"] = json!(m["manager"] == 1);
        }
        crate::company_onboarding_http::expose_duties(&mut members);
        let contracts = query(
            self.db,
            CONTRACTS,
            &[
                self.hash,
                self.device,
                self.org,
                &plan["startDay"].to_string(),
                &plan["endDay"].to_string(),
            ],
        )?
        .all()
        .await?
        .results::<Value>()?;
        Ok((members, contracts))
    }

    async fn detail(&self, id: &str) -> Result<Response> {
        let Some(row) = self.row(id).await? else {
            return self.absent().await;
        };
        let Some(plan) = summary(&row) else {
            return fail(409, "PLAN_INCOMPLETE");
        };
        let Some(book) = book(&row) else {
            return fail(503, "PLAN_CORRUPT");
        };
        let (members, contracts) = self.directory(&row).await?;
        if members.len() > 501 || contracts.len() > 1000 {
            return fail(409, "DIRECTORY_LIMIT");
        }
        let manager = row["manager"] == 1;
        // Revalidate after the directory reads. Non-admin projection needs a
        // single SQL statement, already scoped to the assignment witness.
        if manager {
            let Some(actor) = self.access().await? else {
                return fail(403, "ACCESS_DENIED");
            };
            if actor["actor"] != row["actor"]
                || actor["token"] != row["token"]
                || !members
                    .iter()
                    .any(|m| m["id"] == row["actor"] && m["token"] == row["token"])
            {
                return fail(409, "MEMBER_CHANGED");
            }
        }
        let (groups, tasks) = project(&book, s(&row, "actor"), s(&row, "token"), manager, &members);
        if !manager && tasks.is_empty() {
            return fail(404, "DEPARTURE_NOT_FOUND");
        }
        let mut result = json!({"ok":true,"actor":row["actor"],"canManage":manager,"departure":plan,
             "tasks":tasks,"groups":groups,"members":members,"contracts":contracts});
        if manager {
            result["currency"] = book["currency"].clone();
            result["budgetMinor"] = book["budgetMinor"].clone();
        }
        output(result)
    }

    async fn edit(&self, id: &str, task: Option<String>, body: &Value) -> Result<Response> {
        let Some(revision) = number(&body["expectedRevision"], 0, 999_999_999) else {
            return fail(400, "INVALID_REVISION");
        };
        let Some(planning) = number(&body["planRevision"], 1, 1_000_000_000) else {
            return fail(400, "INVALID_REVISION");
        };
        let Some(row) = self.row(id).await? else {
            return self.absent().await;
        };
        let manager = row["manager"] == 1;
        if task.is_none() && !manager {
            return fail(403, "ACCESS_DENIED");
        }
        if row["archived"] != 0 {
            return fail(409, "DEPARTURE_ARCHIVED");
        }
        if row["planRevision"] != planning || task.is_some() && row["stale"] == 1 {
            return fail(409, "PLAN_CHANGED");
        }
        if row["revision"] != revision {
            return fail(409, "DEPARTURE_CHANGED");
        }
        let Some(old) = book(&row) else {
            return fail(503, "PLAN_CORRUPT");
        };
        let expected = revision.to_string();
        let source = planning.to_string();
        let token = s(&row, "token");
        let saved = if let Some(task_id) = task {
            if !fields(body, &["expectedRevision", "planRevision", "status"])
                || !valid_status(s(body, "status"))
            {
                return fail(422, "INVALID_TASK_STATUS");
            }
            let Some(t) = old["tasks"]
                .as_array()
                .and_then(|tasks| tasks.iter().find(|t| t["id"] == task_id))
            else {
                return fail(404, "TASK_NOT_FOUND");
            };
            if !manager && (t["assigneeID"] != row["actor"] || t["memberToken"] != token) {
                // Never disclose the existence of another employee's task.
                return fail(404, "TASK_NOT_FOUND");
            }
            query(
                self.db,
                STATUS,
                &[
                    self.hash,
                    self.device,
                    self.org,
                    id,
                    &expected,
                    &source,
                    &task_id,
                    s(body, "status"),
                    token,
                ],
            )?
            .first::<Value>(None)
            .await?
        } else {
            let (members, contracts) = self.directory(&row).await?;
            if members.len() > 501 || contracts.len() > 1000 {
                return fail(409, "DIRECTORY_LIMIT");
            }
            let plan = match normalize(body, &row, &old, &members, &contracts) {
                Ok(v) => v.to_string(),
                Err(code @ ("RATE_CHANGED" | "MEMBER_CHANGED" | "PLAN_INCOMPLETE")) => {
                    return fail(409, code)
                }
                Err("PLAN_TOO_LARGE") => return fail(413, "PLAN_TOO_LARGE"),
                Err(code) => return fail(422, code),
            };
            query(
                self.db,
                SAVE,
                &[
                    self.hash,
                    self.device,
                    self.org,
                    id,
                    &expected,
                    &source,
                    &plan,
                    token,
                ],
            )?
            .first::<Value>(None)
            .await?
        };
        if saved.is_none() {
            let Some(current) = self.row(id).await? else {
                return self.absent().await;
            };
            if current["planRevision"] != planning {
                return fail(409, "PLAN_CHANGED");
            }
            if current["revision"] != revision {
                return fail(409, "DEPARTURE_CHANGED");
            }
            return fail(409, "ASSIGNMENT_CHANGED");
        }
        self.detail(id).await
    }
}

fn book(row: &Value) -> Option<Value> {
    if row["revision"] == 0 {
        Some(json!({"tasks":[],"groups":[],"budgetMinor":0,"currency":"USD","mode":"manual"}))
    } else {
        serde_json::from_str(s(row, "book")).ok()
    }
}

pub async fn dispatch(
    db: &D1Database,
    h: &str,
    d: &str,
    org: &str,
    parts: &[&str],
    mut req: Request,
) -> Result<Response> {
    let context = Scope {
        db,
        hash: h,
        device: d,
        org,
    };
    let method = req.method().to_string();
    if method == "GET" && parts.is_empty() {
        return context.list().await;
    }
    let Some(id) = parts
        .first()
        .and_then(|v| uuid(v))
        .map(|s| s.to_ascii_uppercase())
    else {
        return fail(404, "NOT_FOUND");
    };
    if method == "GET" && parts.len() == 1 {
        return context.detail(&id).await;
    }
    if method != "PUT" {
        return fail(404, "NOT_FOUND");
    }
    let task = match parts {
        [_] => None,
        [_, "tasks", key] => match uuid(key) {
            Some(v) => Some(v),
            None => return fail(404, "TASK_NOT_FOUND"),
        },
        _ => return fail(404, "NOT_FOUND"),
    };
    let limit = if task.is_some() { 1024 } else { MAX_BYTES };
    if req
        .headers()
        .get("content-length")?
        .and_then(|n| n.parse::<usize>().ok())
        .is_some_and(|n| n > limit)
    {
        return fail(413, "TOO_LARGE");
    }
    let bytes = req.bytes().await?;
    if bytes.len() > limit {
        return fail(413, "TOO_LARGE");
    }
    let Ok(body) = serde_json::from_slice::<Value>(&bytes) else {
        return fail(400, "INVALID_JSON");
    };
    context.edit(&id, task, &body).await
}
