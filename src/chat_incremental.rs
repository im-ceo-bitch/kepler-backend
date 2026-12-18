//! D1 adapter for authorized chat pagination. No public endpoint is enabled by this module.
use crate::chat_paging::{self, ChatScope, PageRequest};
use kepler_identity::sha256_hex;
use serde_json::Value;
use wasm_bindgen::JsValue;
use worker::{D1Database, Request, Result};

fn args(scope: &ChatScope) -> Vec<JsValue> {
    let mut values = vec![JsValue::from_str(&scope.key())];
    if let Some(id) = scope.account_id() { values.push(JsValue::from_f64(id as f64)); }
    values
}
fn invalid(error: &str) -> worker::Error { worker::Error::RustError(error.into()) }

/// The caller must authenticate and resolve the scope before invoking this function.
/// `None` means the old client did not supply a cursor and needs the legacy response.
pub async fn incremental_chat_page(db: &D1Database, scope: &ChatScope, req: &Request) -> Result<Option<Value>> {
    let url = req.url()?;
    let params = url.query_pairs().map(|(k,v)| (k.into_owned(),v.into_owned())).collect::<Vec<_>>();
    let Some(request) = PageRequest::parse(&params).map_err(invalid)? else { return Ok(None); };
    let version = if let Some(id) = scope.account_id() {
        if id == 0 || id > 9_007_199_254_740_991 { return Err(invalid("INVALID_CHAT_SCOPE")); }
        let rows = db.prepare("SELECT booking_id FROM pilgrim_trips WHERE pilgrim_id=? ORDER BY booking_id")
            .bind(&[JsValue::from_f64(id as f64)])?.all().await?.results::<Value>()?;
        let ids = rows.iter().map(|r| r["booking_id"].as_str().map(str::to_owned).ok_or_else(|| invalid("INVALID_CHAT_SCOPE"))).collect::<Result<Vec<_>>>()?;
        sha256_hex(&scope.version_payload(&ids))
    } else { "booking-v1".into() };
    let (after, reset) = request.effective_cursor(scope, &version, url.path());
    let predicate = scope.scope_sql();
    let mut page_args = args(scope);
    page_args.push(JsValue::from_f64(after as f64));
    let query = format!("SELECT rowid AS chat_cursor, * FROM business_chat_messages WHERE {predicate} AND rowid>? ORDER BY rowid ASC LIMIT 201");
    let rows = db.prepare(&query).bind(&page_args)?.all().await?.results::<Value>()?;
    let read_ids = if request.unread().is_empty() { vec![] } else {
        let placeholders = vec!["?"; request.unread().len()].join(",");
        let query = format!("SELECT id FROM business_chat_messages WHERE {predicate} AND sender_type='client' AND read_by_staff=1 AND id IN ({placeholders})");
        let mut bindings = args(scope);
        bindings.extend(request.unread().iter().map(|v| JsValue::from_str(v)));
        db.prepare(&query).bind(&bindings)?.all().await?.results::<Value>()?.into_iter().map(|r| r["id"].clone()).collect()
    };
    Ok(Some(chat_paging::page(rows, after, read_ids, &version, reset).map_err(invalid)?))
}
