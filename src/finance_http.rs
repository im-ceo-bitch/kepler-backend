//! Financial journal for native organizations. No provider calls or provider credentials.
use crate::{
    active_sale_http::output,
    active_sale_payment_projection::uuid,
    business_http::{fail, query},
    finance_command::Command,
};
use serde_json::{json, Value};
use worker::{D1Database, Request, Response, Result};

#[path = "finance/cash.rs"]
mod cash;

const ACCESS: &str = include_str!("finance/access.sql");
const POST: &str = include_str!("finance/post.sql");
const RECEIPT: &str = include_str!("finance/receipt.sql");
const MEMBERS: &str = include_str!("finance/members.sql");
const ACCOUNTS: &str = include_str!("finance/accounts.sql");
const GROUPS: &str = include_str!("finance/groups.sql");
const TOTALS: &str = include_str!("finance/totals.sql");
const SALES: &str = include_str!("finance/sales.sql");
const PENDING: &str = include_str!("finance/pending.sql");
const SHIFT: &str = include_str!("finance/shift.sql");
const ENTRIES: &str = include_str!("finance/entries.sql");

fn flags(row: &mut Value, names: &[&str]) {
    for k in names {
        row[*k] = json!(row[*k] == 1);
    }
}
fn totals(mut gross: Value, groups: &[Value], accounts: &[Value]) -> Option<Value> {
    let (mut sales, mut due, mut paid, mut partial, mut unpaid) = (0i64, 0i64, 0, 0, 0);
    for g in groups {
        let full = g["totalMinor"].as_i64()?;
        let left = g["dueMinor"].as_i64()?;
        if !(0..=full).contains(&left) {
            return None;
        }
        sales = sales.checked_add(full)?;
        due = due.checked_add(left)?;
        if left == 0 {
            paid += 1;
        } else if left == full {
            unpaid += 1;
        } else {
            partial += 1;
        }
    }
    if sales.checked_sub(due)?
        != gross["receivedMinor"]
            .as_i64()?
            .checked_sub(gross["refundedMinor"].as_i64()?)?
    {
        return None;
    }
    let (mut cash, mut bank) = (0i64, 0i64);
    for a in accounts {
        let n = a["balanceMinor"].as_i64()?;
        if n < 0 || !(0..=n).contains(&a["pendingMinor"].as_i64()?) {
            return None;
        }
        if a["id"] == "bank" {
            bank = n;
        } else {
            cash = cash.checked_add(n)?;
        }
    }
    // Transfers never change company funds. Reconcile both sides before returning a balance.
    let expected = gross["openingMinor"]
        .as_i64()?
        .checked_add(sales.checked_sub(due)?)?
        .checked_sub(gross["expenseMinor"].as_i64()?)?;
    if cash.checked_add(bank)? != expected {
        return None;
    }
    gross["salesMinor"] = json!(sales);
    gross["dueMinor"] = json!(due);
    gross["cashMinor"] = json!(cash);
    gross["bankMinor"] = json!(bank);
    gross["paidGroups"] = json!(paid);
    gross["partialGroups"] = json!(partial);
    gross["unpaidGroups"] = json!(unpaid);
    Some(gross)
}

async fn snapshot(
    db: &D1Database,
    keys: &[&str; 3],
    sale: &str,
    group: &str,
    page: u32,
) -> Result<Response> {
    let offset = (u64::from(page) * 50).to_string();
    let page_args = [keys[0], keys[1], keys[2], sale, group, &offset];
    // D1 batch provides one consistent view. Every query reuses the caller's live lease.
    // Read the isolated subtotal only on the unfiltered first page. Deploying
    // code before the additive migration must not interrupt the cash journal.
    let isolated = page == 0 && sale.is_empty() && group.is_empty()
        && crate::sale_workspace::clock(db, keys).await?.is_some_and(|v| v["hasSandbox"] == 1);
    let mut statements = vec![
            query(db, ACCESS, keys)?,
            query(db, MEMBERS, keys)?,
            query(db, ACCOUNTS, keys)?,
            query(db, &cash::groups(), keys)?,
            query(db, TOTALS, keys)?,
            query(db, SALES, &page_args)?,
            query(db, &cash::journal(PENDING, "j.seq ASC"), &page_args)?,
            query(
                db,
                &cash::journal(ENTRIES, "j.position DESC,j.tie DESC"),
                &page_args,
            )?,
            query(db, SHIFT, keys)?,
            query(db, cash::POCKETS, keys)?,
            query(db, cash::CHECKS, keys)?,
            query(db, include_str!("finance/recent.sql"), keys)?,
        ];
    if isolated {
        statements.push(query(db, include_str!("active_sandbox/finance.sql"), keys)?);
    }
    let rows = db.batch(statements).await?;
    if rows.len() != 12 + usize::from(isolated) {
        return fail(503, "FINANCE_UNAVAILABLE");
    }
    let Some(mut v) = rows[0].results::<Value>()?.into_iter().next() else {
        return fail(403, "ACCESS_DENIED");
    };
    flags(&mut v, &["owner", "cashier", "canCollect", "canRequest"]);
    v["ok"] = json!(true);
    if isolated && v["canRequest"] == true {
        v["sandbox"] = rows[12].results::<Value>()?.into_iter().next().unwrap_or(Value::Null);
    }
    let mut members = rows[1].results::<Value>()?;
    for m in &mut members {
        flags(m, &["cashier"]);
    }
    let mut accounts = rows[2].results::<Value>()?;
    for a in &mut accounts {
        flags(a, &["canOpen", "canRecover"]);
    }
    let Some(shift) = rows[8].results::<Value>()?.into_iter().next() else {
        return fail(503, "FINANCE_UNAVAILABLE");
    };
    if !accounts
        .iter()
        .any(|a| a["id"] == v["uid"] && a["balanceMinor"] == shift["expectedMinor"])
    {
        return fail(503, "FINANCE_REVIEW_REQUIRED");
    }
    let pockets = rows[9].results::<Value>()?;
    for account in &accounts {
        let mut total = 0i64;
        let mut held = 0i64;
        for p in pockets.iter().filter(|p| p["account"] == account["id"]) {
            let consistent = |units: &str, reserved: &str| {
                p[units]
                    .as_i64()
                    .zip(p[reserved].as_i64())
                    .is_some_and(|(n, r)| {
                        (0..=9_007_199_254_740_991).contains(&n) && (0..=n).contains(&r)
                    })
            };
            if !consistent("amountMinor", "pendingMinor")
                || !consistent("bookMinor", "pendingBookMinor")
            {
                return fail(503, "FINANCE_REVIEW_REQUIRED");
            }
            total += p["bookMinor"].as_i64().unwrap_or_default();
            held += p["pendingBookMinor"].as_i64().unwrap_or_default();
        }
        if account["balanceMinor"] != total || account["pendingMinor"] != held {
            return fail(503, "FINANCE_REVIEW_REQUIRED");
        }
    }
    v["pockets"] = Value::Array(pockets);
    let mut checks = rows[10].results::<Value>()?;
    for check in &mut checks {
        flags(check, &["balanced", "dirty"]);
        let Some(details) = check["discrepancies"]
            .as_str()
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
            .filter(Value::is_array)
        else {
            return fail(503, "FINANCE_REVIEW_REQUIRED");
        };
        check["discrepancies"] = details;
    }
    v["checks"] = Value::Array(checks);
    v["shift"] = shift;
    if v["owner"] == true {
        let mut groups = rows[3].results::<Value>()?;
        for g in &mut groups {
            flags(g, &["manual", "hybrid", "iumrah"]);
        }
        let Some(summary) = rows[4]
            .results::<Value>()?
            .into_iter()
            .next()
            .and_then(|x| totals(x, &groups, &accounts))
        else {
            return fail(503, "FINANCE_REVIEW_REQUIRED");
        };
        v["recentDays"] = Value::Array(rows[11].results::<Value>()?);
        v["totals"] = summary;
        v["groups"] = Value::Array(groups);
    } else {
        v["groups"] = json!([]);
        v["totals"] = Value::Null;
    }
    v["members"] = Value::Array(members);
    v["accounts"] = Value::Array(accounts);
    for (idx, name, more) in [
        (5, "sales", "moreSales"),
        (6, "pending", "morePending"),
        (7, "entries", "moreEntries"),
    ] {
        let mut page = rows[idx].results::<Value>()?;
        v[more] = json!(page.len() > 50);
        page.truncate(50);
        if idx == 7 {
            for e in &mut page {
                if let Some(raw) = e["discrepancies"].as_str() {
                    let Ok(items) = serde_json::from_str::<Vec<Value>>(raw) else {
                        return fail(503, "FINANCE_REVIEW_REQUIRED");
                    };
                    e["discrepancies"] = Value::Array(items);
                }
                if let Some(obj) = e.as_object_mut() {
                    obj.remove("position");
                    obj.remove("tie");
                }
            }
        }
        v[name] = Value::Array(page);
    }
    output(v)
}

pub async fn dispatch(
    db: &D1Database,
    h: &str,
    d: &str,
    org: &str,
    parts: &[&str],
    mut req: Request,
) -> Result<Response> {
    let keys = [h, d, org];
    let method = req.method().to_string();
    if method == "GET" {
        if parts == ["revision"] {
            let sql = format!("SELECT a.revision,CASE WHEN a.canRequest=1 THEN coalesce(c.revision,0) END AS sandboxRevision FROM ({ACCESS}) a
               LEFT JOIN kb_sale_clock c ON c.org=a.org AND c.actor=a.uid");
            let Some(access) = query(db, &sql, &keys)?.first::<Value>(None).await? else {
                return fail(403, "ACCESS_DENIED");
            };
            return output(json!({"ok":true,"org":org,"revision":access["revision"],"sandboxRevision":access["sandboxRevision"]}));
        }
        let (sale, group, page) = match parts {
            [] => ("", "", "0"),
            ["page", page] => ("", "", *page),
            ["sale", id, page] if uuid(id) => (*id, "", *page),
            ["group", id, page] if uuid(&id.to_ascii_lowercase()) => ("", *id, *page),
            _ => return fail(404, "NOT_FOUND"),
        };
        let Ok(n) = page.parse::<u32>() else {
            return fail(400, "INVALID_PAGE");
        };
        return snapshot(db, &keys, sale, &group.to_ascii_uppercase(), n).await;
    }
    if method != "POST" || parts != ["entries"] {
        return fail(404, "NOT_FOUND");
    }
    if req
        .headers()
        .get("content-length")?
        .and_then(|v| v.parse::<usize>().ok())
        .is_some_and(|n| n > 4096)
    {
        return fail(413, "TOO_LARGE");
    }
    let bytes = req.bytes().await?;
    if bytes.len() > 4096 {
        return fail(413, "TOO_LARGE");
    }
    let Ok(body) = serde_json::from_slice::<Value>(&bytes) else {
        return fail(422, "INVALID_FINANCE_COMMAND");
    };
    cash::post(db, &keys, body).await
}
