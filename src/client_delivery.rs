//! Client notification outboxes. Only the authoritative client Worker may consume
//! them. Entries and leases remain compatible with pre-cutover outstanding jobs.
use crate::{
    client_booking_http::{fail, field as f, s},
    notification_sound as sound,
};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use kepler_identity::sha256_hex;
use serde_json::{json, Value};
use worker::{D1Database as Db, D1PreparedStatement, Env, Error, Response, Result};
mod contact;
mod provider;
mod push;
mod receipts;

pub const CREATION: &str = r#"INSERT INTO booking_creation_delivery_v1
 (booking_id,request_hash,channel,locale,device_token,environment,push_done,next_attempt_at,created_at)
 SELECT id,?3,?4,?5,?6,?7,?6 IS NULL,?8,?8 FROM bookings
 WHERE id=?1 AND access_token_hash=?2 ON CONFLICT(booking_id) DO NOTHING"#;

fn setting(env: &Env, key: &str) -> String {
    env.secret(key)
        .ok()
        .map(|v| v.to_string())
        .or_else(|| env.var(key).ok().map(|v| v.to_string()))
        .unwrap_or_default()
        .trim()
        .to_owned()
}
pub fn enabled(env: &Env) -> bool {
    crate::client_runtime::live(env) && setting(env, "KEPLER_IOS_DELIVERY") == "live-v1"
}
fn q(db: &Db, sql: &str, args: &[&str]) -> Result<D1PreparedStatement> {
    db.prepare(sql)
        .bind(&args.iter().map(|v| s(v)).collect::<Vec<_>>())
}
async fn one(db: &Db, sql: &str, args: &[&str]) -> Result<Option<Value>> {
    q(db, sql, args)?.first(None).await
}
async fn rows(db: &Db, sql: &str, args: &[&str]) -> Result<Vec<Value>> {
    q(db, sql, args)?.all().await?.results()
}
async fn run(db: &Db, sql: &str, args: &[&str]) -> Result<()> {
    q(db, sql, args)?.run().await?;
    Ok(())
}
fn iso(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}
fn now() -> Result<DateTime<Utc>> {
    Ok(crate::quote_gateway_http::clock()?.0)
}
fn after(t: DateTime<Utc>, minutes: i64) -> String {
    iso(t + Duration::minutes(minutes))
}
fn next(t: DateTime<Utc>, attempts: u64) -> String {
    after(t, (5_i64 << attempts.min(4)).min(60))
}
fn uuid() -> Result<String> {
    crate::active_sale_crypto::uuid().ok_or_else(|| Error::RustError("Entropy unavailable".into()))
}
fn stable_id(source: &str, creation: bool) -> String {
    let h = sha256_hex(source);
    let variant = if creation {
        '8'
    } else {
        char::from_digit(
            8 + (h.as_bytes()[16] as char).to_digit(16).unwrap_or(0) % 4,
            16,
        )
        .unwrap_or('8')
    };
    format!(
        "{}-{}-4{}-{variant}{}-{}",
        &h[..8],
        &h[8..12],
        &h[13..16],
        &h[17..20],
        &h[20..32]
    )
}
fn locale(l: &str) -> &'static str {
    let l = l.to_lowercase().replace('_', "-");
    if l.starts_with("uz-cyr") {
        "uz-cyrl"
    } else if l.starts_with("uz") {
        "uz"
    } else if l.starts_with("en") {
        "en"
    } else {
        "ru"
    }
}

struct Outbox<'a> {
    env: &'a Env,
    hotels: Db,
    bookings: Db,
    copy: Value,
}
impl<'a> Outbox<'a> {
    fn new(env: &'a Env) -> Result<Self> {
        Ok(Self {
            env,
            hotels: env.d1("HOTELS_DB")?,
            bookings: env.d1("BOOKINGS_DB")?,
            copy: serde_json::from_str(include_str!("client_delivery/copy.json"))
                .map_err(|_| Error::RustError("Invalid notification catalog".into()))?,
        })
    }
    async fn booking(&self, id: &str) -> Result<Option<Value>> {
        let Some(mut b)=one(&self.bookings,"SELECT id,status,payload_json,start_date,end_date,lang,created_at,updated_at,traveler_count,total_cents,makkah_hotel,madinah_hotel,flight_name FROM bookings WHERE id=?",&[id]).await? else{return Ok(None)};
        let payload: Value = serde_json::from_str(f(&b, "payload_json"))
            .map_err(|_| Error::RustError("Booking JSON".into()))?;
        b["payload"] = payload;
        Ok(Some(b))
    }
    async fn trip(&self, id: &str) -> Result<Option<Value>> {
        one(&self.hotels, TRIP, &[id]).await
    }
    async fn creation(&self, row: &Value) -> Result<()> {
        let id = f(row, "booking_id");
        let t = now()?;
        let lease = uuid()?;
        let Some(job) = one(&self.bookings, CLAIM, &[id, &iso(t), &lease, &after(t, 2)]).await?
        else {
            return Ok(());
        };
        let mut contact_done = job["contact_done"] == 1;
        let mut push_done = job["push_done"] == 1;
        if let Some(b) = self.booking(id).await? {
            if one(
                &self.hotels,
                "SELECT booking_id FROM booking_tombstones WHERE booking_id=?",
                &[id],
            )
            .await?
            .is_some()
            {
                contact_done = true;
                push_done = true;
            } else {
                if self.trip(id).await?.is_none() {
                    let mut data = b["payload"].clone();
                    if !data.is_object() {
                        return Err(Error::RustError("Invalid booking".into()));
                    }
                    data["id"] = json!(id);
                    data["status"] = b["status"].clone();
                    data["createdAt"] = b["created_at"].clone();
                    data["updatedAt"] = b["updated_at"].clone();
                    let snapshot = crate::booking_identity::AuthorizedBooking {
                        ordered_json: data.to_string(),
                        data,
                    };
                    crate::booking_identity::sync_booking_trip(
                        &self.bookings,
                        &self.hotels,
                        &snapshot,
                    )
                    .await?;
                }
                if let Some(trip) = self.trip(id).await? {
                    if !contact_done {
                        let p = &b["payload"]["pilgrimProfile"];
                        contact_done = match f(&job, "channel") {
                            "email"
                                if !f(p, "emailVerifiedAt").is_empty()
                                    && !f(p, "email").is_empty() =>
                            {
                                run(&self.hotels,"INSERT OR IGNORE INTO iumrah_booking_email_subscriptions(booking_id,email,locale,verified_at) VALUES(?,?,?,?)",&[id,f(p,"email"),f(&job,"locale"),f(p,"emailVerifiedAt")]).await?;
                                true
                            }
                            "sms" => self.enqueue_sms(&b, &trip).await?,
                            _ => true,
                        }
                    }
                    if !push_done {
                        push_done = self.initial_push(&job, &trip).await?
                    }
                }
            }
        } else {
            contact_done = true;
            push_done = true
        }
        // Each done flag denotes a durable handoff to a provider-specific queue.
        run(
            &self.bookings,
            FINISH,
            &[
                id,
                &lease,
                if contact_done { "1" } else { "0" },
                if push_done { "1" } else { "0" },
                &next(t, row["attempts"].as_u64().unwrap_or(0)),
            ],
        )
        .await
    }
    async fn changes(&self) -> Result<()> {
        let t = now()?;
        let events = rows(&self.hotels, CHANGES, &[&after(t, -1440)]).await?;
        for event in events {
            let id = f(&event, "booking_id");
            let status = f(&event, "new_status");
            let event_id = f(&event, "id");
            if let Some(trip) = self.trip(id).await? {
                if f(&trip, "status") == status {
                    if let Some(b) = self.booking(id).await? {
                        self.enqueue_sms(&b, &trip).await?;
                        self.enqueue_push(id, "booking_status", status, event_id, None)
                            .await?;
                    }
                }
            }
            run(
                &self.hotels,
                "INSERT OR IGNORE INTO ios_delivery_events(event_id,handled_at) VALUES(?,?)",
                &[event_id, &iso(t)],
            )
            .await?;
        }
        run(
            &self.hotels,
            "DELETE FROM ios_delivery_events WHERE event_id<>'_started' AND handled_at<?",
            &[&after(t, -7 * 1440)],
        )
        .await
    }
    async fn creations(&self) -> Result<()> {
        let t = now()?;
        let mut errors = false;
        for row in rows(&self.bookings, DUE, &[&iso(t), &after(t, -7 * 1440)]).await? {
            errors |= self.creation(&row).await.is_err()
        }
        if errors {
            return Err(Error::RustError("Creation queue".into()));
        }
        Ok(())
    }
}

const TRIP: &str = r#"SELECT t.status,t.booking_number,t.start_date,t.end_date,a.pilgrim_id AS account_id
 FROM pilgrim_trips t LEFT JOIN iumrah_accounts a ON a.pilgrim_id=t.pilgrim_id WHERE t.booking_id=?1
 AND NOT EXISTS (SELECT 1 FROM booking_tombstones WHERE booking_id=?1)"#;
const CHANGES: &str = r#"SELECT h.id,h.booking_id,h.new_status FROM booking_status_history h
 WHERE h.created_at>=?1 AND h.created_at>=(SELECT handled_at FROM ios_delivery_events WHERE event_id='_started')
 AND h.new_status<>'availability_check' AND NOT EXISTS(SELECT 1 FROM ios_delivery_events e WHERE e.event_id=h.id)
 ORDER BY h.created_at,h.id LIMIT 10"#;
const DUE: &str = r#"SELECT booking_id,attempts FROM booking_creation_delivery_v1
 WHERE (contact_done=0 OR push_done=0) AND next_attempt_at<=?1 AND (lease_until IS NULL OR lease_until<?1)
 AND created_at>?2 ORDER BY next_attempt_at LIMIT 10"#;
const CLAIM: &str = r#"UPDATE booking_creation_delivery_v1 SET lease_token=?3,lease_until=?4,attempts=attempts+1
 WHERE booking_id=?1 AND (contact_done=0 OR push_done=0) AND next_attempt_at<=?2
 AND (lease_until IS NULL OR lease_until<?2) RETURNING *"#;
const FINISH: &str = r#"UPDATE booking_creation_delivery_v1 SET contact_done=CAST(?3 AS INTEGER),push_done=CAST(?4 AS INTEGER),
 next_attempt_at=?5,lease_token=NULL,lease_until=NULL,last_error=CASE WHEN ?3='1' AND ?4='1' THEN NULL ELSE 'CREATION_DISPATCH_RETRY' END,
 device_token=CASE WHEN ?4='1' THEN NULL ELSE device_token END WHERE booking_id=?1 AND lease_token=?2"#;

pub async fn ios_receipts(env: &Env) -> Result<()> {
    if !enabled(env) {
        return Ok(());
    }
    Outbox::new(env)?.receipts().await
}

pub async fn tick(env: &Env) -> Result<()> {
    if !enabled(env) {
        return Ok(());
    }
    let out = Outbox::new(env)?;
    let mut failed = out.creations().await.is_err();
    failed |= out.changes().await.is_err();
    failed |= out.receipts().await.is_err();
    failed |= out.sms().await.is_err();
    failed |= out.email().await.is_err();
    failed |= out.push().await.is_err();
    if failed {
        return Err(Error::RustError("Client delivery retry required".into()));
    }
    Ok(())
}
pub use push::test;
pub fn ready(env: &Env, token: &str) -> bool {
    provider::configured(env, token)
}

/// Flight price alerts use the separate Business topic and its active devices.
/// Never send this staff-only payload to a pilgrim installation.
pub async fn staff_push(env: &Env, title: &str, body: &str, data: &Value) -> Result<usize> {
    if !enabled(env) || !data.is_object() {
        return Ok(0);
    }
    let out = Outbox::new(env)?;
    let db = &out.hotels;
    let mut sess = provider::PushSession::default();
    let mut accepted = 0;
    let devices = rows(db, STAFF_TARGETS, &[sound::BUSINESS_TOPIC]).await?;
    for device in devices {
        let token = f(&device, "device_token");
        if !provider::apple(token) {
            continue;
        }
        let Some(result) = sess
            .to_topic(
                &out,
                &device,
                &uuid()?,
                json!({"title":title,"body":body}),
                data.clone(),
                sound::BUSINESS_TOPIC,
            )
            .await
        else {
            continue;
        };
        if result.state == "sent" {
            accepted += 1
        }
        let _ = run(
            db,
            STAFF_RESULT,
            &[
                result.state,
                &iso(now()?),
                &result.error,
                if result.disable { "1" } else { "0" },
                token,
                f(&device, "updated_at"),
            ],
        )
        .await;
    }
    Ok(accepted)
}
const STAFF_TARGETS: &str = r#"SELECT device_token,environment,COALESCE(NULLIF(app_bundle_id,''),?1) AS app_bundle_id,updated_at
 FROM business_push_devices WHERE enabled=1 AND COALESCE(NULLIF(app_bundle_id,''),?1)=?1 LIMIT 100"#;
const STAFF_RESULT: &str = r#"UPDATE business_push_devices SET last_success_at=CASE WHEN ?1='sent' THEN ?2 ELSE last_success_at END,
 updated_at=?2,last_error=NULLIF(?3,''),enabled=CASE WHEN ?4='1' THEN 0 ELSE enabled END
 WHERE device_token=?5 AND updated_at=?6"#;

/// Device registration often follows checkout. The same deterministic push ID
/// prevents a second delivery when the creation consumer already queued one.
pub async fn registered(
    env: &Env,
    token: &str,
    pilgrim: &str,
    booking: Option<&str>,
    notify: bool,
) -> Result<bool> {
    if !enabled(env) || token.is_empty() {
        return Ok(false);
    }
    let out = Outbox::new(env)?;
    let ids = if let Some(id) = booking {
        vec![id.to_owned()]
    } else if !pilgrim.is_empty() {
        rows(&out.hotels,"SELECT booking_id FROM pilgrim_trips WHERE pilgrim_id=? AND status='availability_check' ORDER BY created_at DESC LIMIT 5",&[pilgrim]).await?.iter().map(|r|f(r,"booking_id").to_owned()).collect()
    } else {
        return Ok(false);
    };
    let mut accepted = false;
    let cutoff = after(now()?, -7 * 1440);
    for id in ids {
        let Some(trip) = out.trip(&id).await? else {
            continue;
        };
        if f(&trip, "status") != "availability_check" {
            continue;
        }
        if (!notify||booking.is_none())&&one(&out.bookings,"SELECT booking_id FROM booking_creation_delivery_v1 WHERE booking_id=? AND created_at>?",&[&id,&cutoff]).await?.is_none(){continue}
        if out
            .enqueue_push(
                &id,
                "booking_created",
                "availability_check",
                "",
                Some(token),
            )
            .await?
        {
            accepted|=one(&out.hotels,"SELECT booking_id FROM booking_initial_push_delivery WHERE booking_id=? AND device_token=? AND result='accepted'",&[&id,token]).await?.is_some();
        }
    }
    Ok(accepted)
}
pub fn normal_token(raw: &str) -> Option<String> {
    let token = raw.trim();
    if provider::apple(token) {
        Some(token.to_ascii_lowercase())
    } else if provider::android(token) {
        Some(token.to_owned())
    } else {
        None
    }
}

mod family;

/// All dispatch gates, including fixture isolation, apply to Family too.
/// The scheduler can retry transient failures only until the event expires.
pub(crate) async fn deliver_family(
    env: &Env,
    device: &Value,
    event: &str,
    kind: &str,
    expires_ms: i64,
) -> (&'static str, bool) {
    let Some(data) = family::message(f(device, "locale"), event, kind) else {
        return ("failed", false);
    };
    let token = f(device, "device_token");
    if !provider::apple(token)
        || !matches!(f(device, "environment"), "development" | "production")
    {
        return ("failed", false);
    }
    if !provider::configured(env, token) {
        return ("pending", false);
    }
    let Ok(db) = env.d1("HOTELS_DB") else {
        return ("pending", false);
    };
    let result = provider::PushSession::default()
        .send_apple(env, &db, device, event, data, sound::PILGRIM_TOPIC, Some(expires_ms))
        .await
        .unwrap_or_else(provider::Delivery::pending);
    (result.state, result.disable)
}
