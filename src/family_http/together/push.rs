//! Device opt-in never implies consent to location, UWB, or a sound request.
//! A notification discloses only an opaque receipt. Opening it must re-run
//! the room projection using the credential that originally opted in.
use super::*;
use futures_util::{stream, StreamExt};
use std::time::Duration;

const LIVE: &str = include_str!("push/live.sql");

fn clock() -> i64 {
    js_sys::Date::now() as i64
}

pub(super) async fn register(c: &Context, b: &Value) -> Result<Response> {
    let Some(enabled) = b["enabled"].as_bool() else {
        return fail(400, BAD);
    };
    let Some(revision @ 1..=9_007_199_254_740_991) = b["revision"].as_i64() else {
        return fail(400, BAD);
    };
    let install = field(b, "installation");
    if !code(install) {
        return fail(400, BAD);
    }
    let key = digest("push-install", install);
    let token = field(b, "token");
    let environment = field(b, "environment");
    let locale = field(b, "locale");
    if enabled {
        if !(32..=256).contains(&token.len())
            || token.len() % 2 != 0
            || !token
                .bytes()
                .all(|v| v.is_ascii_digit() || (b'a'..=b'f').contains(&v))
            || !matches!(environment, "development" | "production")
            || !(2..=35).contains(&locale.len())
            || !locale
                .bytes()
                .all(|v| v.is_ascii_alphanumeric() || matches!(v, b'-' | b'_'))
        {
            return fail(400, BAD);
        }
        if c.observer.is_empty() || verified(c, "").await?.is_empty() {
            return fail(403, DENIED);
        }
    } else if ["token", "environment", "locale"]
        .iter()
        .any(|f| b.get(*f).is_some())
    {
        return fail(400, BAD);
    }
    // A fresh nonce guards every dependent statement inside one D1 batch.
    // Replaying the same revision cannot reattach a token moved elsewhere.
    let nonce = id()?;
    let mut writes = vec![stmt(
        &c.db,
        "INSERT INTO family_push_versions_v8(installation,revision,write_nonce,changed_ms)
        VALUES(?1,?2,?3,?4) ON CONFLICT(installation) DO UPDATE SET
          revision=excluded.revision,write_nonce=excluded.write_nonce,changed_ms=excluded.changed_ms
        WHERE family_push_versions_v8.revision<excluded.revision",
        &[s(&key), n(revision), s(&nonce), n(c.now)],
    )?];
    if enabled {
        // Preserve a queued or delivered tap on harmless app-start refresh.
        // Reassignment of a token, login, logout or rotation cancels old rows.
        writes.push(stmt(&c.db,"DELETE FROM family_push_devices_v8
          WHERE EXISTS(SELECT 1 FROM family_push_versions_v8 WHERE installation=?1 AND write_nonce=?2)
            AND (installation=?1 OR device_token=?3)
            AND NOT (installation=?1 AND device_token=?3 AND environment=?4
              AND principal=?5 AND coalesce(account_hash,'')=?6 AND coalesce(guest_hash,'')=?7)",
            &[s(&key),s(&nonce),s(token),s(environment),s(&c.observer),s(&c.account_hash),s(&c.device)])?);
        writes.push(stmt(&c.db,"INSERT INTO family_push_devices_v8
            (installation,principal,account_hash,guest_hash,device_token,environment,locale)
            SELECT ?1,o.id,nullif(?4,''),nullif(?5,''),?6,?7,?8 FROM family_observers_v2 o
            WHERE o.id=?3 AND EXISTS(SELECT 1 FROM family_push_versions_v8 WHERE installation=?1 AND write_nonce=?2)
              AND ((o.account_id IS NOT NULL AND EXISTS(SELECT 1 FROM iumrah_account_sessions a
                WHERE a.token_hash=?4 AND a.pilgrim_id=o.account_id AND a.revoked_at IS NULL
                  AND a.expires_at>strftime('%Y-%m-%dT%H:%M:%fZ',?9/1000.0,'unixepoch')))
                OR (o.account_id IS NULL AND EXISTS(SELECT 1 FROM family_devices_v2 d WHERE d.token_hash=?5
                  AND d.observer_id=o.id AND d.expires_ms>?9 AND d.upgraded_ms IS NULL)))
            ON CONFLICT(installation) DO UPDATE SET locale=excluded.locale",
            &[s(&key),s(&nonce),s(&c.observer),s(&c.account_hash),s(&c.device),s(token),s(environment),s(locale),n(clock())])?);
        writes.push(stmt(&c.db,"SELECT 1 FROM family_push_versions_v8 v
          JOIN family_push_devices_v8 d ON d.installation=v.installation WHERE v.installation=?1 AND v.revision=?2
          AND d.principal=?3 AND coalesce(d.account_hash,'')=?4 AND coalesce(d.guest_hash,'')=?5
          AND d.device_token=?6 AND d.environment=?7 AND d.locale=?8",
          &[s(&key),n(revision),s(&c.observer),s(&c.account_hash),s(&c.device),s(token),s(environment),s(locale)])?);
    } else {
        // The random 256-bit installation secret can only remove its own
        // endpoint. No credential is needed after logout for delayed opt-out.
        writes.push(stmt(&c.db,"DELETE FROM family_push_devices_v8 WHERE installation=?1
          AND EXISTS(SELECT 1 FROM family_push_versions_v8 WHERE installation=?1 AND write_nonce=?2)",
          &[s(&key),s(&nonce)])?);
        writes.push(stmt(
            &c.db,
            "SELECT 1 FROM family_push_versions_v8 WHERE installation=?1 AND revision=?2
          AND NOT EXISTS(SELECT 1 FROM family_push_devices_v8 WHERE installation=?1)",
            &[s(&key), n(revision)],
        )?);
    }
    if c.db
        .batch(writes)
        .await?
        .last()
        .ok_or_else(error)?
        .results::<Value>()?
        .is_empty()
    {
        return fail(409, CHANGED);
    }
    success()
}

pub(super) fn enqueue(
    c: &Context,
    room: &str,
    kind: &str,
    target: &str,
    end: i64,
) -> Result<D1PreparedStatement> {
    let ttl = if target.is_empty() { 600_000 } else { 120_000 };
    scoped(
        c,
        room,
        include_str!("push/enqueue.sql"),
        &[s(kind), s(target), n(end.min(c.now + ttl))],
    )
}

pub(super) async fn resolve(c: &Context, b: &Value) -> Result<Response> {
    let event = field(b, "eventID").to_ascii_lowercase();
    if event.len() != 36
        || !event.bytes().enumerate().all(|(i, v)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                v == b'-'
            } else {
                v.is_ascii_hexdigit()
            }
        })
    {
        return fail(400, BAD);
    }
    let session = if c.account > 0 {
        &c.account_hash
    } else {
        &c.device
    };
    if c.observer.is_empty() || session.is_empty() {
        return fail(403, DENIED);
    }
    let args = |now| [s(&event), n(now), s(""), s(session)];
    let Some(row) = one(&c.db, LIVE, &args(c.now)).await? else {
        return fail(403, DENIED);
    };
    let room = field(&row, "room");
    let Some(snapshot) = project(c, verified(c, room).await?).await?.pop() else {
        return fail(403, DENIED);
    };
    // Fail closed if a logout, membership change, dismissal or booking
    // cancellation raced the projection.
    if field(&snapshot, "me") != field(&row, "target")
        || one(&c.db, LIVE, &args(clock())).await?.is_none()
    {
        return fail(403, DENIED);
    }
    Response::from_json(&json!({"ok":true,"kind":row["kind"],"room":snapshot}))
}

pub(in crate::family_http) fn wake(
    env: &Env,
    execution: &worker::Context,
    b: &Value,
    observer: &str,
) {
    let (room, principal) = match field(b, "op") {
        "signal" if field(b, "kind") == "help" => (text(b, "roomID"), String::new()),
        "meeting" | "askSound" | "askNearby" => (text(b, "roomID"), String::new()),
        "list" if !observer.is_empty() => (String::new(), observer.to_owned()),
        _ => return,
    };
    let env = env.clone();
    execution.wait_until(async move {
        if drain(&env, &room, &principal, true).await.is_err() {
            worker::console_error!("family notification delivery unavailable")
        }
    });
}

pub(in crate::family_http) async fn scheduled(env: &Env, db: &D1Database, now: i64) -> Result<()> {
    db.batch(vec![
        stmt(db,"DELETE FROM family_push_outbox_v8 WHERE expires_ms<=?1",&[n(now)])?,
        stmt(db,"DELETE FROM family_push_versions_v8 WHERE changed_ms<=?1",&[n(now-30*DAY)])?,
        stmt(db,"DELETE FROM family_push_devices_v8 WHERE account_hash IN
            (SELECT token_hash FROM iumrah_account_sessions WHERE expires_at<=strftime('%Y-%m-%dT%H:%M:%fZ',?1/1000.0,'unixepoch'))",&[n(now)])?,
    ]).await?;
    drain(env, "", "", false).await
}

async fn drain(env: &Env, room: &str, principal: &str, prompt: bool) -> Result<()> {
    let db = env.d1("HOTELS_DB")?;
    let bookings = env.d1("BOOKINGS_DB")?;
    // A brief retry runs within the request's waitUntil window. Further
    // attempts use room activity, a recipient refresh or the existing cron.
    for pass in 0..2 {
        let lease = id()?;
        let batch = rows(
            &db,
            include_str!("push/claim.sql"),
            &[s(&lease), n(clock()), s(room), s(principal)],
        )
        .await?;
        let outcomes = stream::iter(
            batch
                .iter()
                .map(|job| deliver(env, &db, &bookings, &lease, job)),
        )
        .buffer_unordered(4)
        .collect::<Vec<_>>()
        .await;
        let mut retry = false;
        for outcome in outcomes {
            retry |= outcome?
        }
        if pass != 0 || !retry || !prompt {
            break;
        }
        worker::Delay::from(Duration::from_millis(3100)).await;
    }
    Ok(())
}

async fn deliver(
    env: &Env,
    db: &D1Database,
    bookings: &D1Database,
    lease: &str,
    job: &Value,
) -> Result<bool> {
    let event = field(job, "event_id");
    let args = |now| [s(event), n(now), s(lease), s("")];
    let mut state = "failed";
    let mut disable = false;
    if let Some(initial) = one(db, LIVE, &args(clock())).await? {
        let booking = field(&initial, "booking_id");
        let trip = one(
            bookings,
            "SELECT upper(status) AS status,start_date,end_date FROM bookings WHERE id=?1",
            &[s(booking)],
        )
        .await?;
        if let Some(trip) = trip.filter(|v| presentation::safe_trip(v, clock())) {
            // Check the lease, exact session, actor, audience, and live source
            // again after the independent booking read, before any network I/O.
            if let Some(row) = one(db, LIVE, &args(clock())).await? {
                let expires = integer(&row, "expires_ms")
                    .min(integer(&row, "until_ms"))
                    .min(policy::trip_end(&trip));
                if expires > clock() + 1000 && field(&row, "booking_id") == booking {
                    let device = json!({"device_token":row["device_token"],"environment":row["environment"],"locale":row["locale"]});
                    (state, disable) = crate::client_delivery::deliver_family(
                        env,
                        &device,
                        event,
                        field(&row, "kind"),
                        expires,
                    )
                    .await;
                }
            }
        }
    }
    // Delivery results from an older token may never disable its replacement.
    if disable {
        stmt(
            db,
            "DELETE FROM family_push_devices_v8 WHERE installation IN
            (SELECT installation FROM family_push_outbox_v8 WHERE event_id=?1 AND lease=?2)",
            &[s(event), s(lease)],
        )?
        .run()
        .await?;
        return Ok(false);
    }
    let attempts = integer(job, "attempts");
    if state == "pending" && attempts >= 3 {
        state = "failed"
    }
    let next = clock() + if attempts == 1 { 3000 } else { 20000 };
    stmt(
        db,
        "UPDATE family_push_outbox_v8 SET state=?3,next_ms=?4,lease=NULL
        WHERE event_id=?1 AND lease=?2 AND state='pending'",
        &[s(event), s(lease), s(state), n(next)],
    )?
    .run()
    .await?;
    Ok(state == "pending" && attempts == 1)
}
