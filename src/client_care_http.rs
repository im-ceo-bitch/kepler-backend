//! Swift Care, device registration and system feed. Uses the same HOTELS_DB
//! threads as the staff inbox, with independent client authorization and reads.
//! Live test pushes require account ownership, an active session and the delivery gate.
use crate::{
    booking_identity::{authorize_booking, TOMBSTONE},
    business_http::{fail, query},
    chat_paging::{ChatScope, PageRequest},
    notification_sound as sound,
    storage::Storage,
};
use kepler_identity::{
    bearer,
    client_care::{active, message, notification, text, valid_key, ROOT},
    random_token, sha256_hex,
};
use serde_json::{json, Value};
use worker::{D1Database, Env, Error, Request, Response, Result};

pub fn is_path(path: &str) -> bool {
    path.strip_prefix(ROOT).is_some_and(|tail| {
        tail.starts_with("chats/") || tail.starts_with("notifications/") || tail == "push/devices"
    })
}

const ACTIVE_TRIP: &str = r#"SELECT 1 FROM pilgrim_trips t
    WHERE t.pilgrim_id=?1 AND (?2='' OR t.booking_id=?2)
      AND t.status NOT IN ('completed','cancelled')
      AND NOT EXISTS (SELECT 1 FROM booking_tombstones d WHERE d.booking_id=t.booking_id)
    LIMIT 1"#;

struct Actor {
    id: String,
    session_hash: String,
}

pub async fn dispatch(mut req: Request, env: &Env) -> Result<Response> {
    if !crate::client_runtime::live(env)
        && (crate::PRODUCTION_READY
            || env
                .var("KEPLER_IDENTITY_FIXTURE_MODE")
                .ok()
                .map(|v| v.to_string())
                .as_deref()
                != Some("local-fixtures-v1"))
    {
        return fail(503, "IDENTITY_PREVIEW_DISABLED");
    }
    let path = req.path();
    let Some(tail) = path.strip_prefix(ROOT) else {
        return fail(404, "NOT_FOUND");
    };
    let parts = tail.split('/').collect::<Vec<_>>();
    let expected = match parts.as_slice() {
        ["chats", _, "media", _] | ["notifications", "feed"] => "GET",
        ["chats", _, "messages"] if req.method().to_string() == "GET" => "GET",
        ["chats", _, "messages" | "read" | "attachments"]
        | ["push" | "notifications", "devices"]
        | ["notifications", "test"]
        | ["notifications", "feed", _, "read"] => "POST",
        _ => return fail(404, "NOT_FOUND"),
    };
    if req.method().to_string() != expected {
        let mut response = fail(405, "METHOD_NOT_ALLOWED")?;
        response.headers_mut().set("allow", expected)?;
        return Ok(response);
    }
    let now = js_sys::Date::new_0()
        .to_iso_string()
        .as_string()
        .ok_or_else(|| Error::RustError("clock".into()))?;
    let storage = Storage::new(env);
    let db = storage.hotels()?;
    let mut actor = Actor {
        id: String::new(),
        session_hash: String::new(),
    };
    // Never degrade a failed account request to a guest session.
    if let Some(header) = req.headers().get("authorization")? {
        let Some(token) = bearer(&header) else {
            return fail(401, "ACCOUNT_AUTH_REQUIRED");
        };
        actor.session_hash = sha256_hex(token);
        let Some(user) = storage.account(&actor.session_hash, &now).await? else {
            return fail(401, "ACCOUNT_SESSION_EXPIRED");
        };
        actor.id = user.id.to_string();
    }
    if let ["chats", id, ..] = parts.as_slice() {
        let scope = if *id == "account" {
            if actor.id.is_empty() {
                return fail(401, "ACCOUNT_AUTH_REQUIRED");
            }
            if !active_trip(&db, &actor.id, "").await? {
                return fail(403, "ACTIVE_BOOKING_REQUIRED");
            }
            ChatScope::Account(
                actor
                    .id
                    .parse()
                    .map_err(|_| Error::RustError("account".into()))?,
            )
        } else {
            if !valid_key(id) || !booking_proof(&storage, &db, &req, id).await? {
                return fail(403, "BOOKING_ACCESS_DENIED");
            }
            ChatScope::Booking((*id).to_owned())
        };
        return chat(&mut req, env, &db, scope, &parts, &now).await;
    }
    let body = if expected == "POST" {
        let Some(value) = payload(&mut req).await? else {
            return fail(400, "INVALID_JSON");
        };
        value
    } else {
        Value::Null
    };
    if parts == ["push", "devices"] {
        let id = text(&body, "bookingID");
        if !valid_key(id)
            || id == "account"
            || !(if actor.id.is_empty() {
                booking_proof(&storage, &db, &req, id).await?
            } else {
                active_trip(&db, &actor.id, id).await?
            })
        {
            return fail(403, "BOOKING_ACCESS_DENIED");
        }
        return register(env, &db, &actor, &body, &now, Some(id)).await;
    }
    if parts == ["notifications", "test"] {
        if actor.id.is_empty() {
            return fail(401, "ACCOUNT_AUTH_REQUIRED");
        }
        let installation = text(&body, "installationID");
        if !valid_installation(installation) {
            return fail(400, "INVALID_INSTALLATION");
        }
        return crate::client_delivery::test(env, installation, &actor.id, &actor.session_hash)
            .await;
    }
    if parts == ["notifications", "devices"] {
        return register(env, &db, &actor, &body, &now, None).await;
    }
    let query_id = req
        .url()?
        .query_pairs()
        .find(|(k, _)| k == "installationID")
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default();
    let installation = if expected == "GET" {
        query_id.as_str()
    } else {
        text(&body, "installationID")
    };
    if !valid_installation(installation) {
        return fail(400, "INVALID_INSTALLATION");
    }
    feed(&db, &actor, installation, &now, parts.get(2).copied()).await
}

async fn active_trip(db: &D1Database, account: &str, id: &str) -> Result<bool> {
    Ok(query(db, ACTIVE_TRIP, &[account, id])?
        .first::<Value>(None)
        .await?
        .is_some())
}

async fn booking_proof(
    storage: &Storage<'_>,
    db: &D1Database,
    req: &Request,
    id: &str,
) -> Result<bool> {
    let token = req.headers().get("x-booking-token")?.unwrap_or_default();
    if token.is_empty()
        || query(db, TOMBSTONE, &[id])?
            .first::<Value>(None)
            .await?
            .is_some()
    {
        return Ok(false);
    }
    let Some(booking) = authorize_booking(&storage.bookings()?, id, token.trim()).await? else {
        return Ok(false);
    };
    if !active(text(&booking.data, "status")) {
        return Ok(false);
    }
    let trip = query(
        db,
        "SELECT status FROM pilgrim_trips WHERE booking_id=?",
        &[id],
    )?
    .first::<Value>(None)
    .await?;
    Ok(trip.as_ref().is_none_or(|row| active(text(row, "status"))))
}

async fn payload(req: &mut Request) -> Result<Option<Value>> {
    const LIMIT: usize = 24576;
    if !req.headers().get("content-type")?.is_some_and(|s| {
        s.split(';')
            .next()
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"))
    }) || req
        .headers()
        .get("content-length")?
        .and_then(|s| s.parse::<usize>().ok())
        .is_none_or(|n| n > LIMIT)
    {
        return Ok(None);
    }
    let bytes = req.bytes().await?;
    if bytes.len() > LIMIT {
        return Ok(None);
    }
    Ok(serde_json::from_slice::<Value>(&bytes)
        .ok()
        .filter(Value::is_object))
}

const THREAD: &str =
    r#"INSERT INTO business_chat_threads(booking_id) VALUES(?) ON CONFLICT DO NOTHING"#;
const INSERT_TEXT: &str = r#"INSERT INTO business_chat_messages
    (id,booking_id,sender_type,body,client_message_id,read_by_staff)
    VALUES(?1,?2,'client',?3,?4,0) ON CONFLICT DO NOTHING"#;
const INSERT_FILE: &str = r#"INSERT INTO business_chat_attachments
    (id,booking_id,object_key,content_type,byte_size) VALUES(?,?,?,'image/jpeg',?)"#;
const INSERT_PHOTO: &str = r#"INSERT INTO business_chat_messages
    (id,booking_id,sender_type,body,message_type,attachment_id,read_by_staff)
    VALUES(?,?,'client','','image',?,0)"#;
const BUMP_THREAD: &str = r#"UPDATE business_chat_threads
    SET last_message_preview=substr(?1,1,240),last_sender_type='client',
        last_message_at=?2,updated_at=?2,unread_for_staff=1
    WHERE booking_id=?3 AND EXISTS(SELECT 1 FROM business_chat_messages
        WHERE id=?4 AND booking_id=?3 AND sender_type='client')"#;
const FIND_TEXT: &str =
    r#"SELECT * FROM business_chat_messages WHERE booking_id=? AND client_message_id=?"#;
const RECEIPT: &str = r#"INSERT INTO kepler_client_chat_reads(scope_key,message_cursor,opened_at)
    SELECT ?,COALESCE(max(rowid),0),? FROM business_chat_messages
    WHERE sender_type IN ('staff','system') AND {scope}
    ON CONFLICT(scope_key) DO UPDATE SET
        message_cursor=MAX(message_cursor,excluded.message_cursor),
        opened_at=MAX(opened_at,excluded.opened_at)"#;

async fn chat(
    req: &mut Request,
    env: &Env,
    db: &D1Database,
    scope: ChatScope,
    parts: &[&str],
    now: &str,
) -> Result<Response> {
    let public = parts[1];
    let key = scope.key();
    let account = scope.account_id().map(|i| i.to_string());
    let mut bindings = vec![key.as_str()];
    if let Some(id) = &account {
        bindings.push(id)
    }
    let predicate = scope.scope_sql();
    match parts[2] {
        "read" => {
            let mut args = vec![key.as_str(), now];
            args.extend_from_slice(&bindings);
            query(db, &RECEIPT.replace("{scope}", predicate), &args)?
                .run()
                .await?;
            return Response::from_json(&json!({"ok":true}));
        }
        "media" => {
            let id = parts[3];
            if !valid_key(id) {
                return fail(404, "MEDIA_NOT_FOUND");
            }
            bindings.push(id);
            // A different active trip can still authorize the account timeline
            // while this booking awaits object deletion and unlinking.
            let sql=format!("SELECT booking_id,content_type,object_key,byte_size FROM business_chat_attachments a WHERE {predicate} AND id=? AND NOT EXISTS (SELECT 1 FROM booking_tombstones t WHERE t.booking_id=a.booking_id)");
            let Some(row) = query(db, &sql, &bindings)?.first::<Value>(None).await? else {
                return fail(404, "MEDIA_NOT_FOUND");
            };
            let mime = text(&row, "content_type");
            let object = text(&row, "object_key");
            if !matches!(mime, "image/jpeg" | "image/webp" | "image/png")
                || !object.starts_with(&format!("chat/{}/{}.", text(&row, "booking_id"), id))
            {
                return fail(404, "MEDIA_NOT_FOUND");
            }
            let Some(file) = env.bucket("HOTELS_MEDIA")?.get(object).execute().await? else {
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
            response
                .headers_mut()
                .set("cache-control", "private, no-store")?;
            response
                .headers_mut()
                .set("x-content-type-options", "nosniff")?;
            return Ok(response);
        }
        "messages" if req.method().to_string() == "GET" => {
            let params = req.url()?.query_pairs().into_owned().collect::<Vec<_>>();
            if PageRequest::parse(&params).is_err() {
                return fail(400, "INVALID_CHAT_CURSOR");
            }
            let mut page = if let Some(page) =
                crate::chat_incremental::incremental_chat_page(db, &scope, req).await?
            {
                page
            } else {
                // Older builds did not send a cursor. Keep their last 200 messages chronological.
                let sql=format!("SELECT * FROM business_chat_messages WHERE {predicate} ORDER BY rowid DESC LIMIT 200");
                let mut rows = query(db, &sql, &bindings)?
                    .all()
                    .await?
                    .results::<Value>()?;
                rows.reverse();
                json!({"page":rows})
            };
            let rows = page
                .as_object_mut()
                .and_then(|p| p.remove("page"))
                .ok_or_else(|| Error::RustError("chat page".into()))?;
            page["messages"] = Value::Array(
                rows.as_array()
                    .ok_or_else(|| Error::RustError("chat rows".into()))?
                    .iter()
                    .map(|r| message(r, public))
                    .collect(),
            );
            page["bookingID"] = json!(public);
            page["ok"] = json!(true);
            return Response::from_json(&page);
        }
        _ => {}
    }
    let id = random_token().ok_or_else(|| Error::RustError("random".into()))?;
    let mut batch = vec![query(db, THREAD, &[&key])?];
    let mut expected_body = String::new();
    if parts[2] == "attachments" {
        if req.headers().get("content-type")?.as_deref() != Some("image/jpeg") {
            return fail(415, "JPEG_REQUIRED");
        }
        let len = req
            .headers()
            .get("content-length")?
            .and_then(|s| s.parse::<usize>().ok())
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
        let image = random_token().ok_or_else(|| Error::RustError("random".into()))?;
        let object = format!("chat/{key}/{image}.jpg");
        batch.push(query(
            db,
            INSERT_FILE,
            &[&image, &key, &object, &len.to_string()],
        )?);
        batch.push(query(db, INSERT_PHOTO, &[&id, &key, &image])?);
        batch.push(query(db, BUMP_THREAD, &["Фотография", now, &key, &id])?);
        batch.push(query(
            db,
            "SELECT * FROM business_chat_messages WHERE id=?",
            &[&id],
        )?);
        // Do not delete a potentially referenced object after an ambiguous D1 timeout.
        env.bucket("HOTELS_MEDIA")?
            .put(&object, bytes)
            .execute()
            .await?;
    } else {
        let Some(body) = payload(req).await? else {
            return fail(400, "INVALID_JSON");
        };
        let value = text(&body, "body").trim();
        let cid = text(&body, "clientMessageID");
        if !valid_key(cid)
            || cid.len() > 100
            || value.is_empty()
            || value.encode_utf16().count() > 4000
        {
            return fail(422, "INVALID_MESSAGE");
        }
        expected_body = value.to_owned();
        batch.push(query(db, INSERT_TEXT, &[&id, &key, value, cid])?);
        batch.push(query(db, BUMP_THREAD, &[value, now, &key, &id])?);
        batch.push(query(db, FIND_TEXT, &[&key, cid])?);
    }
    let row = db
        .batch(batch)
        .await?
        .pop()
        .ok_or_else(|| Error::RustError("chat result".into()))?
        .results::<Value>()?
        .pop()
        .ok_or_else(|| Error::RustError("chat row".into()))?;
    if row["sender_type"] != "client" || row["body"] != expected_body {
        return fail(409, "MESSAGE_CONFLICT");
    }
    Ok(
        Response::from_json(&json!({"ok":true,"message":message(&row,public)}))?
            .with_status(if row["id"] == id { 201 } else { 200 }),
    )
}

// One device token per installation. Rotation must also clear the old binding so
// a later delivery cannot target the previous installation or the previous user.
const ROTATE_TOKEN: &str = r#"UPDATE client_notification_devices
    SET device_token=NULL,enabled=0,updated_at=?3
    WHERE device_token=?2 AND ?2<>'' AND installation_id<>?1"#;
const RESET_READS: &str = r#"DELETE FROM client_system_notification_reads
    WHERE installation_id=?1 AND EXISTS(SELECT 1 FROM client_notification_devices
       WHERE installation_id=?1 AND COALESCE(CAST(pilgrim_id AS TEXT),'')<>?2)"#;
const DEVICE: &str = r#"INSERT INTO client_notification_devices(
    installation_id,device_token,environment,app_bundle_id,locale,pilgrim_id,
    is_authenticated,has_trip,enabled,account_session_hash,updated_at,last_seen_at)
    VALUES(?1,NULLIF(?2,''),?3,?4,?5,NULLIF(?6,''),?6<>'',?7,1,NULLIF(?8,''),?9,?9)
    ON CONFLICT(installation_id) DO UPDATE SET
    device_token=excluded.device_token,environment=excluded.environment,
    app_bundle_id=excluded.app_bundle_id,locale=excluded.locale,
    pilgrim_id=excluded.pilgrim_id,is_authenticated=excluded.is_authenticated,
    has_trip=excluded.has_trip,enabled=1,account_session_hash=excluded.account_session_hash,
    updated_at=excluded.updated_at,last_seen_at=excluded.last_seen_at,last_error=NULL"#;
const SUBSCRIBE: &str = r#"INSERT INTO client_push_subscriptions(
    device_token,booking_id,environment,app_bundle_id,locale,updated_at)
    VALUES(?1,?2,?3,?4,?5,?6)
    ON CONFLICT(device_token,booking_id) DO UPDATE SET
    environment=excluded.environment,app_bundle_id=excluded.app_bundle_id,locale=excluded.locale,
    enabled=1,updated_at=excluded.updated_at,last_error=NULL"#;

fn valid_installation(s: &str) -> bool {
    valid_key(s) && s.len() >= 16
}

async fn register(
    env: &Env,
    db: &D1Database,
    actor: &Actor,
    body: &Value,
    now: &str,
    booking: Option<&str>,
) -> Result<Response> {
    let token = crate::client_delivery::normal_token(text(body, "deviceToken")).unwrap_or_default();
    let topic = text(body, "appBundleID");
    let environment = text(body, "environment");
    let locale = text(body, "locale");
    let mode = text(body, "soundMode");
    if topic != sound::PILGRIM_TOPIC
        || !matches!(environment, "development" | "production")
        || !valid_key(locale)
        || locale.len() > 32
        || !sound::valid_mode(mode)
        || ((booking.is_some() || !body["deviceToken"].is_null()) && token.is_empty())
    {
        return fail(422, "INVALID_NOTIFICATION_DEVICE");
    }
    if let Some(id) = booking {
        if actor.id.is_empty() {
            query(
                db,
                SUBSCRIBE,
                &[&token, id, environment, topic, locale, now],
            )?
            .run()
            .await?;
        }
    } else {
        let installation = text(body, "installationID");
        if !valid_installation(installation) {
            return fail(422, "INVALID_INSTALLATION");
        }
        // hasTrip is a Swift display hint; never trust it to select a private audience.
        let has_trip = if !actor.id.is_empty() && active_trip(db, &actor.id, "").await? {
            "1"
        } else {
            "0"
        };
        db.batch(vec![
            query(db, ROTATE_TOKEN, &[installation, &token, now])?,
            query(db, RESET_READS, &[installation, &actor.id])?,
            query(db,"UPDATE client_push_subscriptions SET enabled=0 WHERE device_token=?1 AND ?1<>'' AND ?2<>''",&[&token,&actor.id])?,
            query(
                db,
                DEVICE,
                &[
                    installation,
                    &token,
                    environment,
                    topic,
                    locale,
                    &actor.id,
                    has_trip,
                    &actor.session_hash,
                    now,
                ],
            )?,
        ])
        .await?;
    }
    let saved = if token.is_empty() {
        None
    } else {
        sound::d1::save(db, &token, topic, environment, mode, now).await
    };
    let accepted = crate::client_delivery::registered(
        env,
        &token,
        &actor.id,
        booking,
        body["notifyCreated"] == true || !sound::valid_token(&token),
    )
    .await
    .unwrap_or(false);
    Response::from_json(
        &json!({"ok":true,"ready":crate::client_delivery::ready(env,&token),"bookingID":booking,"soundMode":saved,"appBundleID":topic,"initialPushAccepted":accepted,"installationID":body["installationID"]}),
    )
}

// Account-specific rows require BOTH the current session and the installation.
// Membership and expiry are re-evaluated for read receipts, not just feed display.
const VISIBLE: &str = r#"WITH owned AS (
    SELECT booking_id FROM pilgrim_trips t WHERE t.pilgrim_id=?2
      AND t.status NOT IN ('completed','cancelled')
      AND NOT EXISTS(SELECT 1 FROM booking_tombstones b WHERE b.booking_id=t.booking_id)
), visible AS (
    SELECT n.* FROM client_system_notifications n
    JOIN client_notification_devices d ON d.installation_id=?1 AND d.enabled=1
      AND COALESCE(CAST(d.pilgrim_id AS TEXT),'')=?2 AND COALESCE(d.account_session_hash,'')=?3
      AND d.is_authenticated=(?2<>'')
    WHERE n.status='published' AND n.expires_at>?4 AND COALESCE(n.sent_at,n.created_at)<=?4
      AND (n.target_scope='all' OR (n.target_scope='authenticated' AND ?2<>'')
           OR (n.target_scope='guest' AND ?2='')
           OR (n.target_scope='has_trip' AND EXISTS (SELECT 1 FROM owned)))
      AND ((NULLIF(n.destination_booking_id,'') IS NULL AND n.destination<>'booking')
           OR n.destination_booking_id IN (SELECT booking_id FROM owned))
)"#;
const FEED: &str = r#" SELECT n.*, r.opened_at IS NOT NULL AS is_read FROM visible n
    LEFT JOIN client_system_notification_reads r ON r.notification_id=n.id AND r.installation_id=?1
    ORDER BY COALESCE(n.sent_at,n.created_at) DESC, n.id DESC LIMIT 100"#;
const READ: &str = r#" INSERT INTO client_system_notification_reads(notification_id,installation_id,opened_at)
    SELECT id,?1,?4 FROM visible WHERE id=?5
    ON CONFLICT(notification_id,installation_id) DO UPDATE SET opened_at=MIN(opened_at,excluded.opened_at)
    RETURNING notification_id"#;

async fn feed(
    db: &D1Database,
    actor: &Actor,
    installation: &str,
    now: &str,
    read: Option<&str>,
) -> Result<Response> {
    let mut args = vec![
        installation,
        actor.id.as_str(),
        actor.session_hash.as_str(),
        now,
    ];
    if let Some(id) = read {
        args.push(id);
        if !valid_key(id)
            || query(db, &format!("{VISIBLE}{READ}"), &args)?
                .first::<Value>(None)
                .await?
                .is_none()
        {
            return fail(404, "NOTIFICATION_NOT_FOUND");
        }
        return Response::from_json(&json!({"ok":true}));
    }
    let rows = query(db, &format!("{VISIBLE}{FEED}"), &args)?
        .all()
        .await?
        .results::<Value>()?;
    let notifications = rows.iter().map(notification).collect::<Vec<_>>();
    Response::from_json(&json!({"ok":true,"notifications":notifications}))
}
