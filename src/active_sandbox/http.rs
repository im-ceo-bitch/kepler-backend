use super::*;
use crate::{
    active_sale_http::{output, summary},
    business_http::{fail, query},
};
use worker::{D1Database, Response, Result};

const READ: &str = include_str!("read.sql");
const STATUS: &str = include_str!("status.sql");
const CREATE: &str = include_str!("create.sql");
const COMMIT: &str = include_str!("commit.sql");

fn history(row: &Value) -> Result<Vec<Value>> {
    Ok(serde_json::from_str(t(row, "history"))?)
}

fn response(row: &Value) -> Result<Response> {
    output(detail(row, &history(row)?, summary(row)))
}

async fn read(db: &D1Database, keys: &[&str; 4], command: &str) -> Result<Option<Value>> {
    let [h, device, org, sale] = *keys;
    query(db, READ, &[h, device, org, sale, command])?.first::<Value>(None).await
}

pub(crate) async fn get(db: &D1Database, keys: &[&str; 4], status: bool) -> Result<Option<Response>> {
    if status {
        let row = query(db, STATUS, keys)?.first::<Value>(None).await?;
        return row.map(|s| output(json!({"ok":true,"sale":summary(&s)}))).transpose();
    }
    read(db, keys, "").await?.as_ref().map(response).transpose()
}

pub(crate) async fn create(db: &D1Database, keys: &[&str; 3], body: &Value) -> Result<Response> {
    let Some((id, mode, party)) = create_input(body) else {
        return fail(422, "INVALID_SANDBOX_SALE");
    };
    let [h, device, org] = *keys;
    query(db, CREATE, &[h, device, org, &id, mode, &party.to_string()])?.run().await?;
    let Some(row) = read(db, &[h, device, org, &id], "").await? else {
        return fail(409, "SALE_CHANGED_OR_CAPACITY");
    };
    if row["mode"] != mode || row["party"] != party {
        return fail(409, "SALE_CHANGED");
    }
    response(&row)
}

fn replay(row: &Value, cmd: &Command<'_>) -> Result<Response> {
    if row["receipt"].is_string() && cmd.replay(&serde_json::from_str(t(row, "receipt"))?) {
        response(row)
    } else {
        fail(409, "SALE_CHANGED")
    }
}

pub(crate) async fn mutate(db: &D1Database, keys: &[&str; 4], body: &Value) -> Result<Response> {
    let Some(cmd) = Command::parse(body) else {
        return fail(422, "INVALID_SANDBOX_COMMAND");
    };
    let Some(row) = read(db, keys, &cmd.id).await? else {
        return fail(404, "SALE_NOT_FOUND");
    };
    if !row["receipt"].is_null() {
        return replay(&row, &cmd);
    }
    if !cmd.valid(&row, &history(&row)?) {
        return fail(409, "SALE_CHANGED");
    }
    let [h, device, org, sale] = *keys;
    let amount = cmd.amount.map(|x| x.to_string()).unwrap_or_default();
    let slot = cmd.slot.map(|x| x.to_string()).unwrap_or_default();
    // The CAS, command receipt, sale projection and employee clock commit
    // together. Re-reading the receipt also resolves concurrent retries.
    query(db, COMMIT, &[h, device, org, sale, &cmd.id, &cmd.expected.to_string(),
                        cmd.action, &amount, &slot])?.first::<Value>(None).await?;
    let Some(current) = read(db, keys, &cmd.id).await? else {
        return fail(403, "ACCESS_DENIED");
    };
    replay(&current, &cmd)
}
