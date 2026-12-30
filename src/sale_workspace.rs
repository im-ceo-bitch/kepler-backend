//! The company and authenticated personal identity are derived from the lease.
//! No bearer token, passport number or contact data enters a list or URL.
use crate::{
    active_sale_crypto as crypto,
    active_sale_http::{aad, output, t},
    business_http::{fail, query},
};
use serde_json::{json, Value};
use worker::{D1Database, Env, Response, Result};

const CLOCK: &str = include_str!("sale_workspace/clock.sql");
const CLIENTS: &str = include_str!("sale_workspace/clients.sql");

pub(crate) async fn clock(db: &D1Database, a: &[&str]) -> Result<Option<Value>> {
    query(db, CLOCK, a)?.first::<Value>(None).await
}

pub(crate) async fn clients(
    db: &D1Database,
    env: &Env,
    a: &[&str],
    page: &str,
    revision: Option<&str>,
) -> Result<Response> {
    let Some(page) = page.parse::<u32>().ok().filter(|p| *p <= 100_000) else {
        return fail(422, "INVALID_PAGE");
    };
    let Some(start) = clock(db,a).await? else { return fail(403, "ACCESS_DENIED") };
    if page > 0 && revision.and_then(|n| n.parse::<i64>().ok()) != start["revision"].as_i64() {
        return fail(409, "CLIENT_LIST_CHANGED");
    }
    let sql = if start["hasSandbox"] == 1 { include_str!("active_sandbox/clients.sql") } else { CLIENTS };
    let rows = query(db, sql, &[a[0], a[1], a[2], &(page*40).to_string()])?
        .all().await?.results::<Value>()?;
    let mut items = Vec::new();
    for row in rows.iter().take(40) {
        let slot = row["slot"].as_i64().unwrap_or(0);
        if row["mode"].is_string() {
            let (first, last) = crate::active_sandbox::passenger_name(slot);
            items.push(json!({
                "saleID":row["id"],"slot":slot,"revision":row["revision"],
                "name":format!("{first} {last}"),"title":row["title"],
                "startDay":row["start_day"],"state":row["state"],
                "sandboxMode":row["mode"],"sandboxPhase":row["phase"]
            }));
            continue;
        }
        let key = aad(row, &format!("traveler:{slot}"));
        let Some(plain) = crypto::open(env, &key, t(row,"data")).await else {
            return fail(503, "DOCUMENT_VAULT_UNAVAILABLE");
        };
        let Ok(data) = serde_json::from_str::<Value>(&plain) else {
            return fail(503, "DOCUMENT_VAULT_UNAVAILABLE");
        };
        items.push(json!({
            "saleID":row["id"], "slot":slot,"revision":row["revision"],
            "name":format!("{} {}",t(&data,"firstName"),t(&data,"lastName")),
            "title":row["title"], "startDay":row["start_day"], "state":row["state"]
        }));
    }
    let Some(end) = clock(db,a).await? else { return fail(403,"ACCESS_DENIED") };
    if start != end { return fail(409,"CLIENT_LIST_CHANGED"); }
    output(json!({"ok":true,"revision":start["revision"],"page":page,"more":rows.len()>40,"items":items}))
}
