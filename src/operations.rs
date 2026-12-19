//! Bounded local operator workspace. All mutations use the same revision fence.
use crate::business_http::{fail, query};
use kepler_identity::{business_file, contact::normalize_email, random_token, sha256_hex};
use serde_json::{json, Value};
use std::collections::HashSet;
use worker::{D1Database, Error, Request, Response, Result};

const LOAD:&str="SELECT a.role,u.uid,o.legal,coalesce(s.rev,0) rev,coalesce(s.data,'{}') data,s.changed,unixepoch() clock
 FROM kb_access a JOIN kb_actor u ON u.hash=a.hash JOIN kb_org o ON o.id=a.org LEFT JOIN kb_ops s ON s.org=o.id
 WHERE a.hash=?1 AND u.device=?2 AND a.org=?3 AND o.legal!='suspended'";
const RATE:&str="SELECT terms,tier,revision,expires,data FROM kb_rates WHERE org=?1 AND terms=?2 AND tier=?3 AND expires>unixepoch()";
const SAVE:&str="INSERT INTO kb_ops(org,rev,data,changed)
 SELECT a.org,CAST(?4 AS INTEGER)+1,?5,unixepoch() FROM kb_access a JOIN kb_actor u ON u.hash=a.hash JOIN kb_org o ON o.id=a.org
 WHERE a.hash=?1 AND u.device=?2 AND a.org=?3 AND a.role=?6 AND u.uid=?7 AND o.legal=?8 AND unixepoch() < CAST(?9 AS INTEGER)
 AND coalesce((SELECT rev FROM kb_ops WHERE org=?3),0)=CAST(?4 AS INTEGER)
 AND NOT EXISTS(SELECT 1 FROM kb_receipts WHERE org=?3 AND actor=?7 AND key=?10)
 AND (?11='' OR EXISTS(SELECT 1 FROM kb_evidence WHERE org=?3 AND booking=?11 AND paid=1 AND inventory_until>unixepoch() AND terms=?12 AND amount=?13 AND currency=?14 AND reference=?15))
 AND (?16='' OR EXISTS(SELECT 1 FROM kb_rates WHERE org=?3 AND tier=?16 AND terms=?17 AND revision=?18 AND expires>unixepoch() AND data=?19))
 ON CONFLICT(org) DO UPDATE SET data=excluded.data,rev=excluded.rev,changed=excluded.changed WHERE kb_ops.rev=excluded.rev-1 RETURNING rev";
const RECEIPT: &str = "INSERT INTO kb_receipts(org,actor,key,fingerprint,result,rev)
 SELECT ?1,?2,?3,?4,?5,rev FROM kb_ops WHERE org=?1 AND rev=?6 AND json_extract(data,'$.last')=?7";
const ATTACH:&str="INSERT INTO kb_files(org,id,content) SELECT ?1,?2,?3 FROM kb_ops WHERE org=?1 AND json_extract(data,'$.last')=?4";
const PRIOR: &str =
    "SELECT fingerprint,result,rev FROM kb_receipts WHERE org=?1 AND actor=?2 AND key=?3";
const FILE:&str="SELECT content FROM kb_files WHERE org=?1 AND id=?2 AND EXISTS(SELECT 1 FROM kb_access WHERE org=?1 AND hash=?3 AND role IN ('owner','admin','operator'))";
const EVIDENCE:&str="SELECT reference,terms,amount,currency FROM kb_evidence WHERE org=?1 AND booking=?2 AND paid=1 AND inventory_until>unixepoch()";
type Check<T> = std::result::Result<T, &'static str>;
fn txt<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn num(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or(0)
}
fn rows<'a>(s: &'a Value, k: &str) -> impl Iterator<Item = &'a Value> {
    s[k].as_object().into_iter().flat_map(|o| o.values())
}
fn required<'a>(v: &'a Value, k: &str) -> Check<&'a str> {
    let t = txt(v, k).trim();
    if t.is_empty() || t.len() > 256 || t.chars().any(char::is_control) {
        return Err("INVALID_FIELD");
    }
    Ok(t)
}
fn get<'a>(s: &'a Value, k: &str, id: &str) -> Check<&'a Value> {
    let v = &s[k][id];
    if v.is_object() {
        Ok(v)
    } else {
        Err("NOT_FOUND")
    }
}
fn status(b: &Value, now: i64) -> &str {
    if txt(b, "status") == "held" && num(b, "until") <= now {
        "expired"
    } else {
        txt(b, "status")
    }
}
fn active(b: &Value, now: i64) -> bool {
    !matches!(status(b, now), "cancelled" | "expired" | "completed")
}
fn occupied(s: &Value, g: &str, now: i64) -> usize {
    rows(s, "bookings")
        .filter(|b| txt(b, "group") == g && active(b, now))
        .map(|b| b["people"].as_array().map_or(0, Vec::len))
        .sum()
}
fn has(b: &Value, id: &str) -> bool {
    b["people"]
        .as_array()
        .is_some_and(|a| a.iter().any(|x| x == id))
}
fn ready(s: &Value, b: &Value) -> bool {
    b["people"].as_array().is_some_and(|a| {
        a.iter().all(|p| {
            rows(s, "documents")
                .any(|d| d["booking"] == b["id"] && d["client"] == *p && d["status"] == "approved")
        })
    }) && rows(s, "documents")
        .filter(|d| d["booking"] == b["id"])
        .all(|d| d["status"] == "approved")
}
struct Change<'a> {
    action: &'a str,
    body: &'a Value,
    uid: &'a str,
    role: &'a str,
    id: &'a str,
    now: i64,
    legal: &'a str,
    evidence: Value,
    deadline: i64,
    pass: String,
    rate: Value,
}
impl Change<'_> {
    fn apply(&mut self, s: &mut Value) -> Check<String> {
        let Self {
            action,
            body: b,
            uid,
            role,
            id,
            now,
            legal,
            ref evidence,
            ..
        } = *self;
        let manager = matches!(role, "owner" | "admin");
        let target = txt(b, "id");
        let mut changed = id;
        match action {
            "clients" => {
                let name = required(b, "name")?;
                let kind = required(b, "kind")?;
                let lang = required(b, "language")?;
                if !matches!(kind, "adult" | "child" | "infant")
                    || b["reviewed"] != true
                    || b.get("mrz").is_some()
                {
                    return Err("REVIEW_REQUIRED");
                }
                let email = txt(b, "email");
                let phone = txt(b, "phone");
                if (!email.is_empty() && (email.len() > 254 || normalize_email(email).is_none()))
                    || (!phone.is_empty()
                        && (!(7..=15).contains(&phone.trim_start_matches('+').len())
                            || !phone
                                .strip_prefix('+')
                                .unwrap_or(phone)
                                .bytes()
                                .all(|c| c.is_ascii_digit())))
                    || kind == "adult" && email.is_empty() && phone.is_empty()
                {
                    return Err("INVALID_CONTACT");
                }
                let source = required(b, "clientKey")?;
                if rows(s, "clients").any(|c| c["clientKey"] == source) {
                    return Err("DUPLICATE_CLIENT");
                }
                let guardian = txt(b, "guardian");
                if kind != "adult" && get(s, "clients", guardian)?["kind"] != "adult" {
                    return Err("GUARDIAN_REQUIRED");
                }
                if kind == "adult" && !guardian.is_empty() {
                    return Err("INVALID_GUARDIAN");
                }
                let room = txt(b, "room");
                if !matches!(room, "" | "unspecified" | "together" | "separate") {
                    return Err("INVALID_ROOM");
                }
                s["clients"][id] = json!({"id":id,"name":name,"clientKey":source,"kind":kind,"guardian":guardian,"email":email,"phone":phone,"language":lang,"room":room});
            }
            "groups" => {
                if !manager {
                    return Err("FORBIDDEN");
                }
                let (start, end, cutoff, capacity) = (
                    num(b, "start"),
                    num(b, "end"),
                    num(b, "cutoff"),
                    num(b, "capacity"),
                );
                let code = required(b, "code")?;
                if !(1..=10000).contains(&capacity)
                    || cutoff <= now
                    || cutoff > start
                    || end <= start
                    || end > 4102444800
                    || rows(s, "groups").any(|g| g["code"] == code)
                {
                    return Err("INVALID_GROUP");
                }
                s["groups"][id] = json!({"id":id,"name":required(b,"name")?,"code":code,"capacity":capacity,"start":start,"end":end,"cutoff":cutoff,"terms":required(b,"terms")?});
            }
            "void-offer" => {
                if get(s, "offers", target)?["state"] != "open" {
                    return Err("OFFER_CLOSED");
                }
                s["offers"][target]["state"] = json!("void");
                changed = target;
            }
            "offers" | "bookings" => {
                let group = required(b, "group")?;
                let g = get(s, "groups", group)?;
                let list = b["people"].as_array().ok_or("INVALID_PARTY")?;
                if list.is_empty() || list.len() > 100 {
                    return Err("INVALID_PARTY");
                }
                let ids = list
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<HashSet<_>>();
                if ids.len() != list.len() {
                    return Err("DUPLICATE_MEMBER");
                }
                self.deadline = num(g, "cutoff");
                if self.deadline <= now {
                    return Err("SALES_CLOSED");
                }
                for pid in &ids {
                    let c = get(s, "clients", pid)?;
                    if c["kind"] != "adult" && !ids.contains(txt(c, "guardian")) {
                        return Err("GUARDIAN_REQUIRED");
                    }
                    if rows(s, "bookings")
                        .any(|x| x["group"] == group && active(x, now) && has(x, pid))
                    {
                        return Err("ALREADY_BOOKED");
                    }
                }
                if occupied(s, group, now) + ids.len() > num(g, "capacity") as usize {
                    return Err("CAPACITY_EXCEEDED");
                }
                for key in [
                    "price",
                    "total",
                    "amount",
                    "currency",
                    "supplier",
                    "markup",
                    "commission",
                    "payment",
                    "cost",
                    "components",
                    "rate",
                ] {
                    if b.get(key).is_some() {
                        return Err("SERVER_PRICE_ONLY");
                    }
                }
                let rate = &self.rate;
                if action == "offers" {
                    let tier = required(b, "tier")?;
                    let rooms = num(b, "rooms");
                    let mode = required(b, "mode")?;
                    if !matches!(mode, "individual" | "group")
                        || mode == "individual" && list.len() > 5
                    {
                        return Err("INVALID_MODE");
                    }
                    let mut counts = [0i64; 3];
                    for pid in &ids {
                        let idx = match txt(get(s, "clients", pid)?, "kind") {
                            "adult" => 0,
                            "child" => 1,
                            "infant" => 2,
                            _ => return Err("INVALID_PARTY"),
                        };
                        counts[idx] += 1;
                    }
                    let card: Value =
                        serde_json::from_str(txt(rate, "data")).map_err(|_| "RATE_UNAVAILABLE")?;
                    if card["departure"] != g["code"]
                        || card["start"] != g["start"]
                        || card["end"] != g["end"]
                        || card["capacity"] != g["capacity"]
                    {
                        return Err("RATE_ROUTE_MISMATCH");
                    }
                    let price = kepler_pricing::business::quote(
                        &card,
                        tier,
                        counts,
                        rooms,
                        num(g, "capacity"),
                    )?;
                    self.deadline = self.deadline.min(num(rate, "expires")).min(now + 900);
                    if self.deadline <= now {
                        return Err("RATE_EXPIRED");
                    }
                    let previous = txt(b, "previous");
                    let mut version = 1;
                    if !previous.is_empty() {
                        let old = get(s, "offers", previous)?;
                        if old["state"] != "open" || old["group"] != group {
                            return Err("OFFER_CLOSED");
                        }
                        version = num(old, "version") + 1;
                    }
                    let offer = json!({"id":id,"group":group,"people":list,"terms":g["terms"],"tier":tier,"mode":mode,"price":price["client"],"version":version,"previous":previous,"rateVersion":rate["revision"],"state":"open","created":now,"until":self.deadline});
                    if !previous.is_empty() {
                        s["offers"][previous]["state"] = json!("superseded")
                    }
                    s["offers"][id] = offer;
                    s["margins"][id] = price["internal"].clone();
                    s["rateHashes"][id] = json!(sha256_hex(txt(rate, "data")));
                } else {
                    let mut snapshot = g.clone();
                    if b.get("offer").is_some() {
                        let offer_id = required(b, "offer")?;
                        let offer = get(s, "offers", offer_id)?;
                        if offer["group"] != group
                            || offer["people"] != b["people"]
                            || offer["state"] != "open"
                            || offer["terms"] != g["terms"]
                            || num(offer, "until") <= now
                        {
                            return Err("OFFER_MISMATCH");
                        }
                        if offer["rateVersion"] != rate["revision"]
                            || s["rateHashes"][offer_id] != sha256_hex(txt(rate, "data"))
                        {
                            return Err("REPRICE_REQUIRED");
                        }
                        self.deadline = self
                            .deadline
                            .min(num(offer, "until"))
                            .min(num(rate, "expires"));
                        snapshot["price"] = offer["price"].clone();
                        snapshot["offer"] = json!(offer_id);
                        snapshot["mode"] = offer["mode"].clone();
                        snapshot["rateVersion"] = offer["rateVersion"].clone();
                        snapshot["offerVersion"] = offer["version"].clone();
                        s["offers"][offer_id]["state"] = json!("booked");
                        s["offers"][offer_id]["booking"] = json!(id);
                    }

                    s["bookings"][id] = json!({"id":id,"group":group,"people":list,"status":"held","until":(now+900).min(self.deadline),"snapshot":snapshot,"created":now});
                }
            }
            "transition" => {
                let x = get(s, "bookings", target)?;
                let next = required(b, "status")?;
                match (status(x, now), next) {
                    ("held", "cancelled") => self.deadline = num(x, "until"),
                    ("held", "confirmed") => {
                        if !manager || legal != "verified" {
                            return Err("VERIFICATION_REQUIRED");
                        }
                        if evidence["terms"] != x["snapshot"]["terms"]
                            || num(evidence, "amount") <= 0
                            || txt(evidence, "currency").len() != 3
                            || txt(evidence, "reference").is_empty()
                        {
                            return Err("EVIDENCE_REQUIRED");
                        }
                        let price = &x["snapshot"]["price"];
                        if num(price, "total") != num(evidence, "amount")
                            || price["currency"] != evidence["currency"]
                            || txt(&x["snapshot"], "offer").is_empty()
                        {
                            return Err("PRICE_MISMATCH");
                        }
                        self.deadline = num(x, "until");
                        s["bookings"][target]["payment"] = evidence.clone();
                    }
                    ("confirmed", "documents_ready") if manager && ready(s, x) => {}
                    ("documents_ready", "traveling")
                        if manager && ready(s, x) && now >= num(&x["snapshot"], "start") => {}
                    ("traveling", "completed") if manager && now >= num(&x["snapshot"], "end") => {}
                    _ => return Err("INVALID_TRANSITION"),
                }
                s["bookings"][target]["status"] = json!(next);
                changed = target;
            }
            "documents" => {
                let book = required(b, "booking")?;
                let person = required(b, "client")?;
                let x = get(s, "bookings", book)?;
                if !has(x, person) || !matches!(status(x, now), "held" | "confirmed") {
                    return Err("INVALID_DOCUMENT_OWNER");
                }
                if x["status"] == "held" {
                    self.deadline = num(x, "until")
                }
                let label = required(b, "label")?;
                if rows(s, "documents")
                    .any(|d| d["booking"] == book && d["client"] == person && d["label"] == label)
                {
                    return Err("DUPLICATE_DOCUMENT");
                }
                s["documents"][id] = json!({"id":id,"label":label,"booking":book,"client":person,"status":"required"});
            }
            "upload" | "review" => {
                let d = get(s, "documents", target)?;
                let x = get(s, "bookings", txt(d, "booking"))?;
                if !matches!(status(x, now), "held" | "confirmed") {
                    return Err("BOOKING_CLOSED");
                }
                if x["status"] == "held" {
                    self.deadline = num(x, "until")
                }
                if action == "upload" {
                    if !matches!(txt(d, "status"), "required" | "rejected") {
                        return Err("INVALID_DOCUMENT_STATE");
                    }
                    let data = business_file(txt(b, "content")).ok_or("INVALID_FILE")?;
                    let mime = if data.starts_with(b"%PDF-") && data.ends_with(b"%%EOF") {
                        "application/pdf"
                    } else if data.starts_with(&[255, 216, 255]) && data.ends_with(&[255, 217]) {
                        "image/jpeg"
                    } else {
                        return Err("INVALID_FILE");
                    };
                    if data.len() > 192 * 1024 {
                        return Err("FILE_TOO_LARGE");
                    }
                    let d = &mut s["documents"][target];
                    d["file"] = json!(id);
                    d["mime"] = json!(mime);
                    d["uploadedBy"] = json!(uid);
                    d["status"] = json!("submitted");
                } else {
                    if !manager
                        || d["status"] != "submitted"
                        || !matches!(txt(b, "status"), "approved" | "rejected")
                    {
                        return Err("REVIEW_DENIED");
                    }
                    s["documents"][target]["status"] = b["status"].clone();
                }
                changed = target;
            }
            "tasks" => {
                let group = required(b, "group")?;
                get(s, "groups", group)?;
                let due = num(b, "due");
                if !(1..4102444800).contains(&due) {
                    return Err("INVALID_DATE");
                }
                s["tasks"][id] = json!({"id":id,"title":required(b,"title")?,"group":group,"due":due,"done":false,"createdBy":uid});
            }
            "complete" => {
                if get(s, "tasks", target)?["done"] == true {
                    return Err("ALREADY_DONE");
                }
                s["tasks"][target]["done"] = json!(true);
                changed = target;
            }
            "invite" | "withdraw" => {
                let book = required(b, "booking")?;
                let person = required(b, "client")?;
                let booking = get(s, "bookings", book)?;
                let client = get(s, "clients", person)?;
                if !has(booking, person)
                    || client["kind"] != "adult"
                    || !matches!(
                        status(booking, now),
                        "held" | "confirmed" | "documents_ready"
                    )
                {
                    return Err("INVALID_PARTICIPANT");
                }
                let email = normalize_email(txt(client, "email")).ok_or("EMAIL_REQUIRED")?;
                let until = if booking["status"] == "held" {
                    num(booking, "until")
                } else {
                    now + 86400
                };
                self.deadline = until;
                let old = &s["passes"][book][person];
                if old["accepted"] == true {
                    return Err("ALREADY_ACCEPTED");
                }
                s["passes"][book][person] = if action == "withdraw" {
                    Value::Null
                } else {
                    json!({"digest":sha256_hex(&self.pass),"email":email,"accepted":false,"until":until})
                };
                changed = book;
            }
            "read" => {
                get(s, "notifications", target)?;
                s["read"][uid][target] = json!(true);
                return Ok(target.to_string());
            }
            _ => return Err("UNKNOWN_ACTION"),
        }
        s["notifications"][id] = json!({"id":id,"action":action,"target":changed,"at":now});
        Ok(changed.to_string())
    }
}
fn read(s: &Value, kind: &str, filter: &str, uid: &str, now: i64, viewer: bool) -> Check<Value> {
    let mut calendar = Vec::new();
    let mut seats = 0;
    let mut groups = Vec::new();
    for g in rows(s, "groups") {
        let count = occupied(s, txt(g, "id"), now);
        seats += count;
        let mut item = g.clone();
        item["occupied"] = json!(count);
        item["free"] = json!(num(g, "capacity") - count as i64);
        groups.push(item);
        for event in ["cutoff", "start", "end"] {
            calendar.push(json!({"type":event,"id":g["id"],"at":g[event]}))
        }
    }
    for task in rows(s, "tasks").filter(|t| t["done"] == false) {
        calendar.push(json!({"type":"task","id":task["id"],"at":task["due"]}))
    }
    calendar.sort_by_key(|x| num(x, "at"));
    if kind == "overview" {
        let upcoming = calendar
            .iter()
            .find(|x| x["type"] == "start" && num(x, "at") >= now);
        return Ok(
            json!({"groups":groups.len(),"clients":rows(s,"clients").count(),"occupied":seats,"activeBookings":rows(s,"bookings").filter(|b|active(b,now)).count(),"openTasks":rows(s,"tasks").filter(|t|t["done"]==false).count(),"pendingDocuments":rows(s,"documents").filter(|d|d["status"]!="approved"&&active(&s["bookings"][txt(d,"booking")],now)).count(),"nextDeparture":upcoming,"revenue":null,"scope":"workspace_only"}),
        );
    }
    if viewer {
        return Err("FORBIDDEN");
    }
    let mut out = vec![];
    match kind {
        "offers" => {
            for offer in rows(s, "offers") {
                let mut item = offer.clone();
                if item["state"] == "open" && num(&item, "until") <= now {
                    item["state"] = json!("expired")
                }
                out.push(item);
            }
        }
        "calendar" => out = calendar,
        "groups" => out = groups,
        "clients" | "tasks" => out.extend(rows(s, kind).cloned()),
        "bookings" | "history" | "roster" => {
            if kind == "history" {
                get(s, "clients", filter)?;
            } else if kind == "roster" {
                get(s, "groups", filter)?;
            }
            for b in rows(s, "bookings") {
                if kind == "history" {
                    if has(b, filter) {
                        out.push(json!({"id":b["id"],"group":b["group"],"status":status(b,now),"created":b["created"]}))
                    }
                } else if kind == "roster" {
                    if b["group"] == filter && active(b, now) {
                        for p in b["people"].as_array().ok_or("INVALID_PARTY")? {
                            out.push(json!({"client":p,"booking":b["id"],"status":status(b,now),"accepted":s["passes"][txt(b,"id")][p.as_str().unwrap_or("")]["accepted"]==true}))
                        }
                    }
                } else {
                    let mut v = b.clone();
                    v["status"] = json!(status(b, now));
                    v["documentsReady"] = json!(ready(s, b));
                    out.push(v)
                }
            }
        }
        "documents" => {
            get(s, "clients", filter)?;
            out.extend(rows(s, kind).filter(|d| d["client"] == filter).cloned())
        }
        "notifications" => {
            for n in rows(s, kind) {
                let mut v = n.clone();
                v["read"] = json!(s["read"][uid][txt(n, "id")] == true);
                out.push(v)
            }
            out.reverse()
        }
        _ => return Err("NOT_FOUND"),
    }
    Ok(Value::Array(out))
}
fn err() -> Error {
    Error::RustError("workspace unavailable".into())
}
pub async fn dispatch(
    env: &worker::Env,
    db: &D1Database,
    h: &str,
    device: &str,
    org: &str,
    path: &[&str],
    mut req: Request,
) -> Result<Response> {
    let method = req.method().to_string();
    let body = if method == "POST" {
        let max = if path == ["upload"] { 270000 } else { 16384 };
        if req
            .headers()
            .get("content-length")?
            .and_then(|v| v.parse::<usize>().ok())
            .is_some_and(|n| n > max)
        {
            return fail(413, "TOO_LARGE");
        }
        let bytes = req.bytes().await?;
        if bytes.len() > max {
            return fail(413, "TOO_LARGE");
        }
        let Ok(data) = serde_json::from_slice::<Value>(&bytes) else {
            return fail(400, "INVALID_JSON");
        };
        data
    } else if method == "GET" {
        Value::Null
    } else {
        return fail(405, "METHOD_NOT_ALLOWED");
    };
    if path == ["participate"] && method == "POST" {
        return participate(db, h, device, org, &body).await;
    }
    let Some(row) = query(db, LOAD, &[h, device, org])?
        .first::<Value>(None)
        .await?
    else {
        return fail(403, "ACCESS_DENIED");
    };
    let role = txt(&row, "role");
    let uid = txt(&row, "uid");
    let now = num(&row, "clock");
    let rev = num(&row, "rev");
    let mut s: Value = serde_json::from_str(txt(&row, "data")).map_err(|_| err())?;
    let (action, filter) = match path {
        [a] => (*a, ""),
        [a, b]
            if method == "GET"
                && matches!(
                    *a,
                    "history" | "roster" | "documents" | "files" | "margin" | "providers"
                ) =>
        {
            (*a, *b)
        }
        _ => return fail(404, "NOT_FOUND"),
    };
    if method == "GET" {
        if action == "providers" && crate::gateway::enabled(env) && role != "viewer" {
            let jobs=query(db,"SELECT j.service,j.provider,j.state,j.attempt,j.valid_until FROM kb_job j JOIN kb_access a ON j.org=a.org WHERE j.org=?1 AND booking=?2 AND a.hash=?3 AND a.role!='viewer' ORDER BY service",&[org,filter,h])?.all().await?.results::<Value>()?;
            return Response::from_json(&json!({"ok":true,"environment":"sandbox","data":jobs}));
        }
        if action == "margin" {
            if !matches!(role, "owner" | "admin") {
                return fail(403, "FORBIDDEN");
            }
            let Ok(report) = get(&s, "margins", filter) else {
                return fail(404, "NOT_FOUND");
            };
            return Response::from_json(
                &json!({"ok":true,"revision":rev,"asOf":now,"data":report}),
            );
        }
        if action == "files" && role != "viewer" {
            let d = &s["documents"][filter];
            let Some(file) = query(db, FILE, &[org, txt(d, "file"), h])?
                .first::<Value>(None)
                .await?
            else {
                return fail(404, "NOT_FOUND");
            };
            return Response::from_json(
                &json!({"ok":true,"content":file["content"],"mime":d["mime"],"revision":rev}),
            );
        }
        return match read(&s, action, filter, uid, now, role == "viewer") {
            Ok(data) => Response::from_json(
                &json!({"ok":true,"revision":rev,"asOf":now,"updatedAt":row["changed"],"data":data}),
            ),
            Err(code) => fail(if code == "FORBIDDEN" { 403 } else { 404 }, code),
        };
    }
    if role == "viewer" {
        return fail(403, "FORBIDDEN");
    }
    let key = txt(&body, "requestID");
    if !(16..=100).contains(&key.len())
        || !key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
    {
        return fail(400, "REQUEST_ID_REQUIRED");
    }
    let mut canonical = body.clone();
    canonical.sort_all_objects();
    let digest = sha256_hex(&format!("{action}:{canonical}"));
    if let Some(prior) = query(db, PRIOR, &[org, uid, key])?
        .first::<Value>(None)
        .await?
    {
        if prior["fingerprint"] != digest {
            return fail(409, "IDEMPOTENCY_CONFLICT");
        }
        return Response::from_json(
            &json!({"ok":true,"id":prior["result"],"revision":prior["rev"],"replayed":true}),
        );
    }
    if body["revision"].as_i64() != Some(rev) {
        return fail(409, "STALE_REVISION");
    }
    let nonce = random_token().ok_or_else(err)?;
    let confirm = action == "transition" && body["status"] == "confirmed";
    let booking = if confirm { txt(&body, "id") } else { "" };
    let proof = if confirm {
        query(db, EVIDENCE, &[org, booking])?
            .first::<Value>(None)
            .await?
            .unwrap_or_default()
    } else {
        Value::Null
    };
    let rate = if action == "offers" || action == "bookings" && body.get("offer").is_some() {
        let terms = txt(&s["groups"][txt(&body, "group")], "terms");
        let tier = if action == "offers" {
            txt(&body, "tier")
        } else {
            txt(&s["offers"][txt(&body, "offer")], "tier")
        };
        let Some(rate) = query(db, RATE, &[org, terms, tier])?
            .first::<Value>(None)
            .await?
        else {
            return fail(409, "RATE_UNAVAILABLE");
        };
        rate
    } else {
        Value::Null
    };
    let mut change = Change {
        rate,
        action,
        body: &body,
        uid,
        role,
        id: &nonce,
        now,
        legal: txt(&row, "legal"),
        evidence: proof,
        deadline: now + 30,
        pass: random_token().ok_or_else(err)?,
    };
    let result = match change.apply(&mut s) {
        Ok(v) => v,
        Err(c) => {
            return fail(
                match c {
                    "FORBIDDEN" | "VERIFICATION_REQUIRED" | "REVIEW_DENIED" => 403,
                    "NOT_FOUND" => 404,
                    "INVALID_FIELD" | "INVALID_CONTACT" | "INVALID_FILE" | "REVIEW_REQUIRED" => 400,
                    _ => 409,
                },
                c,
            )
        }
    };
    s["last"] = json!(nonce);
    let data = s.to_string();
    if data.len() > 900000 {
        return fail(413, "WORKSPACE_LIMIT");
    }
    let e = &change.evidence;
    let mut batch = vec![
        query(
            db,
            SAVE,
            &[
                h,
                device,
                org,
                &rev.to_string(),
                &data,
                role,
                uid,
                txt(&row, "legal"),
                &change.deadline.to_string(),
                key,
                booking,
                txt(e, "terms"),
                &num(e, "amount").to_string(),
                txt(e, "currency"),
                txt(e, "reference"),
                txt(&change.rate, "tier"),
                txt(&change.rate, "terms"),
                &num(&change.rate, "revision").to_string(),
                txt(&change.rate, "data"),
            ],
        )?,
        query(
            db,
            RECEIPT,
            &[
                org,
                uid,
                key,
                &digest,
                &result,
                &(rev + 1).to_string(),
                &nonce,
            ],
        )?,
    ];
    if action == "bookings" && body.get("offer").is_some() && crate::gateway::enabled(env) {
        batch.extend(crate::gateway::jobs(
            env,
            db,
            org,
            &nonce,
            &s["bookings"][&nonce],
            &s["margins"][txt(&body, "offer")],
        )?);
    }
    if action == "upload" {
        batch.push(query(
            db,
            ATTACH,
            &[org, &nonce, txt(&body, "content"), &nonce],
        )?)
    }
    let res = db.batch(batch).await?;
    if res.first().ok_or_else(err)?.results::<Value>()?.is_empty() {
        return fail(409, "STALE_REVISION");
    }
    if action == "invite" {
        return Response::from_json(
            &json!({"ok":true,"id":result,"revision":rev+1,"replayed":false,"token":change.pass}),
        );
    }
    Response::from_json(&json!({"ok":true,"id":result,"revision":rev+1,"replayed":false}))
}

// A personal invitation never grants organization access. Do not include the roster in replies.
async fn participate(
    db: &D1Database,
    h: &str,
    device: &str,
    org: &str,
    b: &Value,
) -> Result<Response> {
    let book = txt(b, "booking");
    let person = txt(b, "client");
    let sql="SELECT s.rev,s.data,a.email,a.uid,unixepoch() clock FROM kb_ops s JOIN kb_org o ON o.id=s.org JOIN kb_actor a ON a.hash=?2 AND a.device=?3 WHERE s.org=?1 AND o.legal!='suspended'";
    let Some(row) = query(db, sql, &[org, h, device])?
        .first::<Value>(None)
        .await?
    else {
        return fail(403, "INVITATION_INVALID");
    };
    let mut s: Value = serde_json::from_str(txt(&row, "data")).map_err(|_| err())?;
    let now = num(&row, "clock");
    let pass = &s["passes"][book][person];
    let booking = &s["bookings"][book];
    let until = num(pass, "until");
    if until <= now
        || pass["email"] != row["email"]
        || pass["accepted"] != false
        || pass["digest"] != sha256_hex(txt(b, "token"))
        || !has(booking, person)
        || !matches!(
            status(booking, now),
            "held" | "confirmed" | "documents_ready"
        )
    {
        return fail(403, "INVITATION_INVALID");
    }
    s["passes"][book][person] = json!({"accepted":true,"uid":row["uid"]});
    let id = random_token().ok_or_else(err)?;
    s["notifications"][&id] = json!({"id":id,"action":"participate","target":book,"at":now});
    let update="UPDATE kb_ops SET data=?1,rev=rev+1,changed=unixepoch() WHERE org=?2 AND rev=?3 AND unixepoch()<CAST(?4 AS INTEGER) AND EXISTS(SELECT 1 FROM kb_actor WHERE hash=?5 AND device=?6 AND email=?7 AND uid=?8) AND EXISTS(SELECT 1 FROM kb_org WHERE id=?2 AND legal!='suspended') RETURNING rev";
    let data = s.to_string();
    if data.len() > 900000 {
        return fail(413, "WORKSPACE_LIMIT");
    }
    if query(
        db,
        update,
        &[
            &data,
            org,
            &num(&row, "rev").to_string(),
            &until.to_string(),
            h,
            device,
            txt(&row, "email"),
            txt(&row, "uid"),
        ],
    )?
    .first::<Value>(None)
    .await?
    .is_none()
    {
        return fail(409, "CONFLICT");
    }
    Response::from_json(&json!({"ok":true,"accepted":true}))
}
