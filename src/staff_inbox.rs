const THREADS: &str = r#"WITH mapped AS (
    SELECT th.*, COALESCE(a.pilgrim_id, direct.pilgrim_id) AS owner_id,
      CASE WHEN COALESCE(a.pilgrim_id,direct.pilgrim_id) IS NOT NULL THEN 'care-pilgrim:'||COALESCE(a.pilgrim_id,direct.pilgrim_id) ELSE th.booking_id END AS chat_id
    FROM business_chat_threads th
    LEFT JOIN pilgrim_trips t ON t.booking_id=th.booking_id
    LEFT JOIN iumrah_accounts a ON a.pilgrim_id=t.pilgrim_id
    LEFT JOIN iumrah_accounts direct ON th.booking_id='care-pilgrim:'||direct.pilgrim_id
    WHERE th.booking_id NOT LIKE 'care-pilgrim:%' OR direct.pilgrim_id IS NOT NULL
  ), ranked AS (
    SELECT *,ROW_NUMBER() OVER(PARTITION BY chat_id ORDER BY COALESCE(last_message_at,updated_at) DESC,booking_id DESC) AS rn,
      MAX(CASE WHEN EXISTS(SELECT 1 FROM business_chat_messages m WHERE m.booking_id=mapped.booking_id AND m.sender_type='client' AND m.read_by_staff=0) THEN 1 ELSE 0 END) OVER(PARTITION BY chat_id) AS unread
    FROM mapped
  ) SELECT r.*,p.display_name,p.first_name,p.last_name,
    CASE WHEN r.owner_id IS NULL THEN r.booking_id ELSE (SELECT booking_id FROM pilgrim_trips WHERE pilgrim_id=r.owner_id ORDER BY CASE WHEN status IN ('completed','cancelled') THEN 1 ELSE 0 END,created_at DESC,booking_id DESC LIMIT 1) END AS representative_booking,
    CASE WHEN r.owner_id IS NULL THEN 1 ELSE (SELECT COUNT(*) FROM pilgrim_trips WHERE pilgrim_id=r.owner_id) END AS trip_count
    FROM ranked r LEFT JOIN pilgrims p ON p.id=r.owner_id WHERE r.rn=1
    ORDER BY COALESCE(r.last_message_at,r.updated_at) DESC LIMIT 300"#;
use crate::{
    business_http::{self, fail, query},
    chat_paging::{ChatScope, PageRequest},
    notification_sound as sound,
};
use kepler_identity::{cookie, random_token, sha256_hex, verify_staff_token, STAFF_COOKIE};
use serde_json::{json, Value};
use worker::{D1Database, Env, Error, Request, Response, Result};
const ROOT: &str = "/api/admin/hotels/";
pub fn handles(path: &str) -> bool {
    path.strip_prefix(ROOT)
        .is_some_and(|s| s == "chats" || s.starts_with("chats/") || s.starts_with("push/"))
}
fn t<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn valid(s: &str) -> bool {
    (1..=180).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-.:".contains(&c))
}
fn message(v: &Value) -> Value {
    json!({"id":v["id"],"bookingID":v["booking_id"],"senderType":v["sender_type"],"senderName":v["sender_name"],"body":v["body"],"createdAt":v["created_at"],"messageType":v["message_type"],"attachmentID":v["attachment_id"],"attachmentURL":if valid(t(v,"attachment_id"))&&valid(t(v,"booking_id")){Some(format!("{ROOT}chats/{}/media/{}",t(v,"booking_id").replace(':',"%3A"),t(v,"attachment_id")))}else{None},"readByStaff":v["read_by_staff"]==1})
}
async fn resolve(db: &D1Database, key: &str) -> Result<Option<ChatScope>> {
    if !valid(key) {
        return Ok(None);
    }
    let direct = key.starts_with("care-pilgrim:");
    let sql = if direct {
        "SELECT pilgrim_id AS account FROM iumrah_accounts WHERE 'care-pilgrim:'||pilgrim_id=?1"
    } else {
        "SELECT a.pilgrim_id AS account FROM (SELECT ?1 AS k) x LEFT JOIN pilgrim_trips t ON t.booking_id=x.k LEFT JOIN iumrah_accounts a ON a.pilgrim_id=t.pilgrim_id WHERE t.booking_id IS NOT NULL OR EXISTS(SELECT 1 FROM business_chat_threads WHERE booking_id=?1)"
    };
    let Some(row) = query(db, sql, &[key])?.first::<Value>(None).await? else {
        return Ok(None);
    };
    Ok(match row["account"].as_u64() {
        Some(n @ 1..=9007199254740991) => Some(ChatScope::Account(n)),
        None if !direct && row["account"].is_null() => Some(ChatScope::Booking(key.into())),
        _ => None,
    })
}
async fn payload(req: &mut Request) -> Option<Value> {
    if req.headers().get("Content-Type").ok()??.split(';').next()? != "application/json"
        || req
            .headers()
            .get("content-length")
            .ok()??
            .parse::<usize>()
            .ok()?
            > 24576
    {
        return None;
    }
    let bytes = req.bytes().await.ok()?;
    if bytes.len() > 24576 {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}
pub async fn dispatch(mut req: Request, env: &Env) -> Result<Response> {
    if !business_http::enabled(env) {
        return fail(503, "BUSINESS_PREVIEW_DISABLED");
    }
    if req.headers().get("sec-fetch-site")?.as_deref() == Some("cross-site")
        || req.headers().get("origin")?.is_some_and(|o| {
            !req.url()
                .is_ok_and(|u| u.origin().ascii_serialization() == o)
        })
    {
        return fail(403, "ORIGIN_NOT_ALLOWED");
    }
    let raw = cookie(
        &req.headers().get("cookie")?.unwrap_or_default(),
        STAFF_COOKIE,
    )
    .unwrap_or_default();
    let Some(user) = verify_staff_token(
        &raw,
        &business_http::key(env),
        js_sys::Date::now() as u64 / 1000,
    ) else {
        return fail(401, "SESSION_REAUTH_REQUIRED");
    };
    if user.role != "superadmin" || !business_http::authorized(&req, env, &raw).await? {
        return fail(401, "SESSION_REAUTH_REQUIRED");
    }
    let db = env.d1("HOTELS_DB")?;
    let path = req.path();
    let parts = path.trim_start_matches(ROOT).split('/').collect::<Vec<_>>();
    let method = req.method().to_string();
    match (parts.as_slice(), method.as_str()) {
        (["push", "devices"], "POST") => {
            let Some(v) = payload(&mut req).await else {
                return fail(400, "INVALID_JSON");
            };
            let (token, environment, mode) = (
                t(&v, "deviceToken"),
                t(&v, "environment"),
                t(&v, "soundMode"),
            );
            if !sound::valid_token(token)
                || !sound::valid_mode(mode)
                || !matches!(environment, "development" | "production")
            {
                return fail(400, "INVALID_DEVICE");
            }
            let now = String::from(js_sys::Date::new_0().to_iso_string());
            let topic = sound::BUSINESS_TOPIC;
            db.batch(vec![query(&db,"INSERT INTO business_push_devices(device_token,staff_login,environment,app_bundle_id,enabled,updated_at) VALUES(?,?,?,?,0,?) ON CONFLICT(device_token) DO UPDATE SET staff_login=excluded.staff_login,environment=excluded.environment,app_bundle_id=excluded.app_bundle_id,enabled=0,updated_at=excluded.updated_at",&[token,&user.sub,environment,topic,&now])?,query(&db,sound::SAVE,&[token,topic,environment,mode,&now])?]).await?;
            return Response::from_json(&json!({"ok":true,"ready":false,"soundMode":mode}));
        }
        (["push", "status"], "GET") => {
            let row = query(
                &db,
                "SELECT COUNT(*) AS n FROM business_push_devices WHERE staff_login=? AND enabled=1",
                &[&user.sub],
            )?
            .first::<Value>(None)
            .await?
            .unwrap_or_default();
            return Response::from_json(&json!({"ok":true,"configured":false,"devices":row["n"]}));
        }
        (["push", "test"], "POST") => return fail(503, "DELIVERY_DISABLED"),
        (["chats"], "GET") => {
            let rows = db.prepare(THREADS).all().await?.results::<Value>()?;
            let threads=rows.iter().map(|r|json!({"bookingID":r.get("representative_booking").filter(|v|v.is_string()).unwrap_or(&r["chat_id"]),"conversationID":r["chat_id"],"pilgrimName":r["display_name"],"tripCount":r["trip_count"],"lastMessageAt":r.get("last_message_at").filter(|v|v.is_string()).unwrap_or(&r["updated_at"]),"lastMessagePreview":r["last_message_preview"],"lastSenderType":r["last_sender_type"],"unreadForStaff":r["unread"]==1})).collect::<Vec<_>>();
            return Response::from_json(&json!({"ok":true,"threads":threads}));
        }
        (["chats", _, "messages"], "GET" | "POST")
        | (["chats", _], "GET")
        | (["chats", _, "attachments"], "POST")
        | (["chats", _, "media", _], "GET")
        | (["chats", _, "read"], "POST") => {}
        _ => return fail(404, "NOT_FOUND"),
    }
    let requested = parts[1].replace("%3A", ":").replace("%3a", ":");
    let Some(scope) = resolve(&db, &requested).await? else {
        return fail(404, "CHAT_NOT_FOUND");
    };
    let key = scope.key();
    let account = scope.account_id().map(|i| i.to_string());
    let mut args = vec![key.as_str()];
    if let Some(id) = &account {
        args.push(id)
    }
    let predicate = scope.scope_sql();
    if parts.get(2) == Some(&"media") {
        let id = parts[3];
        if !valid(id) {
            return fail(404, "MEDIA_NOT_FOUND");
        }
        args.push(id);
        let Some(row) = query(
            &db,
            &format!("SELECT * FROM business_chat_attachments WHERE {predicate} AND id=?"),
            &args,
        )?
        .first::<Value>(None)
        .await?
        else {
            return fail(404, "MEDIA_NOT_FOUND");
        };
        let mime = t(&row, "content_type");
        let obj = t(&row, "object_key");
        if !matches!(mime, "image/jpeg" | "image/webp" | "image/png")
            || !obj.starts_with(&format!("chat/{}/{}.", t(&row, "booking_id"), id))
        {
            return fail(404, "MEDIA_NOT_FOUND");
        }
        let Some(file) = env.bucket("HOTELS_MEDIA")?.get(obj).execute().await? else {
            return fail(404, "MEDIA_NOT_FOUND");
        };
        if file.size() > 12_000_000 || Some(file.size()) != row["byte_size"].as_u64() {
            return fail(503, "MEDIA_SIZE_MISMATCH");
        }
        let bytes = file
            .body()
            .ok_or_else(|| Error::RustError("media".into()))?
            .bytes()
            .await?;
        let mut response = Response::from_bytes(bytes)?;
        response.headers_mut().set("content-type", mime)?;
        return Ok(response);
    }
    if parts.get(2) == Some(&"attachments") {
        if req.headers().get("content-type")?.as_deref() != Some("image/jpeg") {
            return fail(415, "JPEG_REQUIRED");
        }
        let len = req
            .headers()
            .get("content-length")?
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0);
        if !(16..=12_000_000).contains(&len) {
            return fail(413, "INVALID_SIZE");
        }
        let bytes = req.bytes().await?;
        if bytes.len() != len
            || !bytes.starts_with(&[255, 216, 255])
            || !bytes.ends_with(&[255, 217])
        {
            return fail(422, "INVALID_JPEG");
        }
        let id = random_token().ok_or_else(|| Error::RustError("random".into()))?;
        let attachment = random_token().ok_or_else(|| Error::RustError("random".into()))?;
        let object = format!("chat/{key}/{attachment}.jpg");
        let batch=vec![
        query(&db,"INSERT INTO business_chat_threads(booking_id) VALUES(?) ON CONFLICT DO NOTHING",&[&key])?,
        query(&db,"INSERT INTO business_chat_attachments(id,booking_id,object_key,content_type,byte_size) VALUES(?,?,?,'image/jpeg',?)",&[&attachment,&key,&object,&len.to_string()])?,
        query(&db,"INSERT INTO business_chat_messages(id,booking_id,sender_type,sender_name,body,message_type,attachment_id) VALUES(?,?,'staff',?,'','image',?)",&[&id,&key,&user.display_name,&attachment])?,
        query(&db,"UPDATE business_chat_threads SET last_message_preview='Фотография',last_sender_type='staff',last_message_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE booking_id=?",&[&key])?,
        query(&db,"INSERT INTO kb_chat_outbox(message_id,created_at) VALUES(?,unixepoch())",&[&id])?,
        query(&db,"SELECT * FROM business_chat_messages WHERE id=?",&[&id])?];
        let bucket = env.bucket("HOTELS_MEDIA")?;
        bucket.put(&object, bytes).execute().await?;
        // A timeout can occur after D1 commits. Never delete a possibly linked file on an ambiguous result.
        let row = db
            .batch(batch)
            .await?
            .pop()
            .unwrap()
            .results::<Value>()?
            .pop()
            .unwrap_or_default();
        return Ok(
            Response::from_json(&json!({"ok":true,"message":message(&row)}))?.with_status(201),
        );
    }
    let params = req.url()?.query_pairs().into_owned().collect::<Vec<_>>();
    if method == "GET" {
        if PageRequest::parse(&params).is_err() {
            return fail(400, "INVALID_CHAT_CURSOR");
        }
        if let Some(mut v) =
            crate::chat_incremental::incremental_chat_page(&db, &scope, &req).await?
        {
            let rows = v.as_object_mut().unwrap().remove("page").unwrap();
            v["messages"] = Value::Array(rows.as_array().unwrap().iter().map(message).collect());
            v["bookingID"] = json!(key);
            v["ok"] = json!(true);
            return Response::from_json(&v);
        }
        let rows=query(&db,&format!("SELECT * FROM business_chat_messages WHERE {predicate} ORDER BY created_at,id LIMIT 500"),&args)?.all().await?.results::<Value>()?;
        return Response::from_json(
            &json!({"ok":true,"bookingID":key,"messages":rows.iter().map(message).collect::<Vec<_>>()}),
        );
    }
    if parts[2] == "read" {
        let param = |name: &str| {
            params
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str())
        };
        let mut update=format!("UPDATE business_chat_messages SET read_by_staff=1 WHERE {predicate} AND sender_type='client' AND read_by_staff=0");
        let mut bound = args.clone();
        let snapshot;
        if let Some(c) = param("through") {
            if c.is_empty() || c.len() > 15 || !c.bytes().all(|b| b.is_ascii_digit()) {
                return fail(400, "INVALID_CHAT_CURSOR");
            }
            update.push_str(" AND rowid<=CAST(? AS INTEGER)");
            bound.push(c);
            let version = if let Some(id) = &account {
                let rows = query(
                    &db,
                    "SELECT booking_id FROM pilgrim_trips WHERE pilgrim_id=? ORDER BY booking_id",
                    &[id],
                )?
                .all()
                .await?
                .results::<Value>()?;
                let trips = rows
                    .iter()
                    .map(|v| t(v, "booking_id").to_string())
                    .collect::<Vec<_>>();
                snapshot = json!(trips).to_string();
                update.push_str(" AND (SELECT json_group_array(booking_id) FROM (SELECT booking_id FROM pilgrim_trips WHERE pilgrim_id=? ORDER BY booking_id))=?");
                bound.extend([id.as_str(), snapshot.as_str()]);
                sha256_hex(&scope.version_payload(&trips))
            } else {
                "booking-v1".into()
            };
            if param("scope") != Some(&version) {
                return fail(409, "CHAT_SCOPE_CHANGED");
            }
        }
        db.batch(vec![query(&db,&update,&bound)?,query(&db,&format!("UPDATE business_chat_threads SET unread_for_staff=EXISTS(SELECT 1 FROM business_chat_messages m WHERE m.booking_id=business_chat_threads.booking_id AND m.sender_type='client' AND m.read_by_staff=0) WHERE {predicate}"),&args)?]).await?;
        return Response::from_json(&json!({"ok":true}));
    }
    let Some(v) = payload(&mut req).await else {
        return fail(400, "INVALID_JSON");
    };
    let body = t(&v, "body").trim();
    let cid = t(&v, "clientMessageID");
    if !valid(cid) || body.is_empty() || body.chars().count() > 4000 {
        return fail(400, "INVALID_MESSAGE");
    }
    let id = random_token().ok_or_else(|| Error::RustError("random".into()))?;
    let mut res=db.batch(vec![
 query(&db,"INSERT INTO business_chat_threads(booking_id) VALUES(?) ON CONFLICT DO NOTHING",&[&key])?,
 query(&db,"INSERT INTO business_chat_messages(id,booking_id,sender_type,sender_name,body,client_message_id) VALUES(?,?,'staff',?,?,?) ON CONFLICT DO NOTHING",&[&id,&key,&user.display_name,body,cid])?,
 query(&db,"UPDATE business_chat_threads SET last_message_preview=substr(?1,1,240),last_sender_type='staff',last_message_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE booking_id=?2 AND EXISTS(SELECT 1 FROM business_chat_messages WHERE id=?3)",&[body,&key,&id])?,
 query(&db,"INSERT INTO kb_chat_outbox(message_id,created_at) SELECT id,unixepoch() FROM business_chat_messages WHERE id=?",&[&id])?,
 query(&db,"SELECT * FROM business_chat_messages WHERE booking_id=? AND client_message_id=?",&[&key,cid])?
 ]).await?;
    let row = res
        .pop()
        .unwrap()
        .results::<Value>()?
        .pop()
        .unwrap_or_default();
    if row["sender_type"] != "staff" || row["body"] != body {
        return fail(409, "MESSAGE_CONFLICT");
    }
    Ok(
        Response::from_json(&json!({"ok":true,"message":message(&row)}))?
            .with_status(if row["id"] == id { 201 } else { 200 }),
    )
}
