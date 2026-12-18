//! Pure cursor and scope contract from HotelsWorker/chat-incremental.js and care-identity.js.
//! A scope must be constructed only after caller authorization; never from an untrusted account ID.
use serde_json::{json, Value};
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatScope {
    Booking(String),
    Account(u64),
}
impl ChatScope {
    pub fn key(&self) -> String {
        match self {
            Self::Booking(key) => key.clone(),
            Self::Account(id) => format!("care-pilgrim:{id}"),
        }
    }
    pub fn account_id(&self) -> Option<u64> {
        match self { Self::Account(id) => Some(*id), _ => None }
    }
    pub fn scope_sql(&self) -> &'static str {
        match self {
            Self::Booking(_) => "booking_id=?",
            Self::Account(_) => "(booking_id=? OR booking_id IN (SELECT booking_id FROM pilgrim_trips WHERE pilgrim_id=?))",
        }
    }
    pub fn version_payload(&self, booking_ids: &[String]) -> String {
        let mut keys = vec![self.key()];
        keys.extend_from_slice(booking_ids);
        json!(keys).to_string()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct PageRequest {
    raw_after: String,
    after: u64,
    supplied_scope: Option<String>,
    unread: Vec<String>,
}
impl PageRequest {
    pub fn parse(params: &[(String, String)]) -> Result<Option<Self>, &'static str> {
        let Some((_, raw)) = params.iter().find(|(k, _)| k == "after") else { return Ok(None); };
        if raw.is_empty() || raw.len() > 15 || !raw.bytes().all(|b| b.is_ascii_digit()) {
            return Err("INVALID_CHAT_CURSOR");
        }
        let after = raw.parse::<u64>().map_err(|_| "INVALID_CHAT_CURSOR")?;
        let supplied_scope = params.iter().find(|(k, _)| k == "scope").map(|(_, v)| v.clone());
        let mut seen = HashSet::new();
        let unread = params.iter().filter(|(k, v)| k == "unread" && !v.is_empty() && v.len() <= 100 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
            .filter(|(_, v)| seen.insert(v.clone())).take(80).map(|(_, v)| v.clone()).collect();
        Ok(Some(Self { raw_after: raw.clone(), after, supplied_scope, unread }))
    }
    pub fn effective_cursor(&self, scope: &ChatScope, version: &str, path: &str) -> (u64, bool) {
        let reset = scope.account_id().is_some() && self.supplied_scope.as_deref() != Some(version)
            && (self.supplied_scope.is_some() || self.raw_after == "0" || path.contains("/client/chats/account/"));
        (if reset { 0 } else { self.after }, reset)
    }
    pub fn unread(&self) -> &[String] { &self.unread }
}

/// Input must be sorted by ascending rowid and fetched with LIMIT 201.
pub fn page(mut rows: Vec<Value>, after: u64, read_ids: Vec<Value>, version: &str, reset: bool) -> Result<Value, &'static str> {
    let more = rows.len() > 200;
    rows.truncate(200);
    let mut cursor = after;
    for row in &rows {
        let next = row["chat_cursor"].as_u64().filter(|v| *v > cursor && *v <= 9_007_199_254_740_991).ok_or("INVALID_CHAT_ROW_CURSOR")?;
        cursor = next;
    }
    Ok(json!({"page": rows, "nextCursor": cursor.to_string(), "hasMore": more, "staffReadMessageIDs": read_ids, "scopeVersion": version, "reset": reset}))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn params(items: &[(&str, &str)]) -> Vec<(String, String)> { items.iter().map(|(k,v)| (k.to_string(), v.to_string())).collect() }
    #[test]
    fn legacy_and_invalid_cursor() {
        assert!(PageRequest::parse(&[]).unwrap().is_none());
        for raw in ["", "-1", "NaN", "1.5", "9999999999999999", "１２", " 1"] {
            assert_eq!(PageRequest::parse(&params(&[("after",raw)])), Err("INVALID_CHAT_CURSOR"));
        }
    }
    #[test]
    fn scope_change_resets_account_only() {
        let req = PageRequest::parse(&params(&[("after","100"),("scope","old")])).unwrap().unwrap();
        assert_eq!(req.effective_cursor(&ChatScope::Account(7),"new","/messages"),(0,true));
        assert_eq!(req.effective_cursor(&ChatScope::Account(7),"old","/messages"),(100,false));
        assert_eq!(req.effective_cursor(&ChatScope::Booking("b".into()),"booking-v1","/messages"),(100,false));
        assert_eq!(ChatScope::Account(7).version_payload(&["a".into(),"b".into()]),r#"["care-pilgrim:7","a","b"]"#);
    }
    #[test]
    fn unread_filter_and_limit() {
        let mut q = params(&[("after","0"),("unread","one"),("unread","one"),("unread","bad id")]);
        q.extend((0..100).map(|i| ("unread".into(),format!("m{i}"))));
        let p = PageRequest::parse(&q).unwrap().unwrap();
        assert_eq!(p.unread().len(),80);
        assert_eq!(p.unread()[0],"one");
        assert_eq!(p.unread()[79],"m78");
    }
    #[test]
    fn pages_and_empty_delta() {
        let rows = (1..=201).map(|i| json!({"chat_cursor":i,"id":format!("m{i}")})).collect();
        let p = page(rows,0,vec![],"booking-v1",false).unwrap();
        assert_eq!(p["page"].as_array().unwrap().len(),200);
        assert_eq!(p["nextCursor"],"200");
        assert_eq!(p["hasMore"],true);
        let empty = page(vec![],200,vec![json!("m1")],"booking-v1",false).unwrap();
        assert_eq!(empty["nextCursor"],"200");
        assert_eq!(empty["staffReadMessageIDs"],json!(["m1"]));
        assert!(page(vec![json!({"chat_cursor":1})],200,vec![],"v",false).is_err());
    }
}
