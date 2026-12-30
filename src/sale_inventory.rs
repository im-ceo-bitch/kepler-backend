//! One read per inventory snapshot, one conditional write per acquisition.
//! Initial admission and the transition to reserved are enforced inside
//! the active sale statements by the additive business15 triggers.
use crate::{
    active_sale_http::output,
    business_http::{fail, query},
};
use serde_json::{json, Value};
use worker::{D1Database, Response, Result};

const LIST: &str = include_str!("sale_inventory/list.sql");
const DETAIL: &str = include_str!("sale_inventory/detail.sql");
const RENEW: &str = include_str!("sale_inventory/renew.sql");

fn snapshot(mut row: Value) -> Value {
    let count = |name: &str| row[name].as_i64().unwrap_or(0);
    let free = count("capacity") - count("held") - count("reserved");
    row["available"] = json!(free.max(0));
    row["open"] = json!(row["open"] == 1);
    row["current"] = json!(row["current"] == 1);
    row
}

pub(crate) async fn list(db: &D1Database, args: &[&str]) -> Result<Response> {
    let rows = query(db, LIST, args)?.all().await?.results::<Value>()?;
    if rows.len() > 500 {
        return fail(409, "PLANNING_PAGE_REQUIRED");
    }
    let items = rows.into_iter().map(snapshot).collect::<Vec<_>>();
    output(json!({"ok":true, "items":items}))
}

pub(crate) async fn detail(db: &D1Database, args: &[&str]) -> Result<Option<Value>> {
    Ok(query(db, DETAIL, args)?.first::<Value>(None).await?.map(snapshot))
}

pub(crate) async fn renew(db: &D1Database, args: &[&str]) -> Result<bool> {
    Ok(query(db, RENEW, args)?.first::<Value>(None).await?.is_some())
}
