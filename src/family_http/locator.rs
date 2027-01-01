//! A location grant and a publishing session have independent lifetimes.
//! Every operation targets one invitation, checked again at the SQL write.
use super::*;
use policy::{in_trip, revision_matches, until, Grant, CHANGED, DENIED};

fn timestamp(body: &Value, key: &str) -> Option<i64> {
    body[key]
        .as_f64()
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|v| v as i64)
}
pub(super) fn session_hash(id: &str, request: &str) -> String {
    digest("stream", &format!("{id}:{request}"))
}
fn permits(grant: &Grant, kind: &str) -> bool {
    match kind {
        "refresh" => {
            grant.has("location") && grant.has("refreshLocation") && !grant.location_paused
        }
        "checkIn" => grant.has("checkIn"),
        _ => false,
    }
}
pub(super) fn pending(out: &mut Value, row: &Value, grant: &Grant, now: i64) {
    let mut requests = Vec::new();
    for (kind, at, expiry) in [
        ("refresh", "refresh_ms", "refresh_expiry"),
        ("checkIn", "checkin_ms", "checkin_expiry"),
    ] {
        if permits(grant, kind) && integer(row, expiry) > now && integer(row, at) <= now {
            requests.push(json!({"kind":kind,"at":row[at]}));
        }
    }
    if !requests.is_empty() {
        out["requests"] = json!(requests);
    }
}

pub(super) async fn dispatch(c: &Context, body: &Value) -> Result<Response> {
    let ident = field(body, "id");
    let action = field(body, "action");
    let fields: &[&str] = match action {
        "startLocation" | "stopLocation" => &["requestKey", "until"],
        "ask" => &["kind"],
        "acknowledge" => &["kind", "at"],
        _ => return fail(400, BAD),
    };
    if !code(ident)
        || (!c.device.is_empty() && c.account > 0)
        || body.as_object().is_none_or(|map| {
            map.keys().any(|key| {
                !matches!(key.as_str(), "action" | "id" | "revision")
                    && !fields.contains(&key.as_str())
            })
        })
    {
        return fail(400, BAD);
    }
    let Some(row) = lookup(c, false, ident).await? else {
        return fail(404, "INVITE_UNAVAILABLE");
    };
    let owner = integer(&row, "owner_id");
    if action == "ask" {
        if c.observer.is_empty() || field(&row, "observer_id") != c.observer {
            return fail(403, "WRONG_RECIPIENT");
        }
    } else if c.account == 0 || owner != c.account {
        return fail(403, "OWNER_REQUIRED");
    }
    // A keyed stop never depends on the booking service, GPS or notifications.
    if action == "stopLocation" {
        return stop(c, &row, body).await;
    }
    if !revision_matches(&row, body, true) {
        return fail(409, CHANGED);
    }
    let Some(grant) = Grant::read(&row) else {
        return fail(403, DENIED);
    };
    if presentation::state(c, &row) != "active" || integer(&row, "paused") != 0 {
        return fail(403, DENIED);
    }
    let Some(data) = trip(c, owner, field(&row, "booking_id")).await? else {
        return fail(410, "TRIP_UNAVAILABLE");
    };
    if !in_trip(c, &row, &data) || until(&row, &data) <= js_sys::Date::now() as i64 {
        return fail(403, DENIED);
    }
    if action == "startLocation" {
        if !grant.has("location") || grant.location_paused {
            return fail(403, DENIED);
        }
        return start(c, &row, &data, body).await;
    }
    let kind = field(body, "kind");
    if !matches!(kind, "refresh" | "checkIn") {
        return fail(400, BAD);
    }
    if !permits(&grant, kind) {
        return fail(403, DENIED);
    }
    if action == "ask" {
        return ask(c, &row, &data, kind).await;
    }
    let Some(at) = timestamp(body, "at") else {
        return fail(400, BAD);
    };
    // A stale dismissal cannot dismiss a newer prompt. This does not create
    // a signal, authorize a GPS fix, change the grant or inform the viewer.
    stmt(&c.db,"UPDATE family_requests_v6 SET answered=1 WHERE invitation_id=?1
        AND revision=?2 AND kind=?3 AND at_ms=?4 AND EXISTS(
          SELECT 1 FROM family_invitations_v2 i WHERE i.id=?1 AND i.owner_id=?5 AND i.state='active')",
        &[s(ident),n(integer(&row,"revision")),s(kind),n(at),n(c.account)])?.run().await?;
    success()
}

async fn start(c: &Context, row: &Value, data: &Value, body: &Value) -> Result<Response> {
    let Some(requested) = timestamp(body, "until") else {
        return fail(400, BAD);
    };
    let key = field(body, "requestKey");
    let now = js_sys::Date::now() as i64;
    let end = requested.min(now + DAY).min(until(row, data));
    if !code(key) || requested > now + DAY + 60_000 || end <= now {
        return fail(400, BAD);
    }
    let id = field(row, "id");
    let version = integer(row, "revision");
    let hash = session_hash(id, key);
    // Keep a stable deadline on retry. When two streams are both clipped to
    // the same trip deadline, give the newer one a distinct millisecond so a
    // delayed stop-by-deadline from a different installation cannot stop it.
    let commands=vec![
        stmt(&c.db,"DELETE FROM family_streams_v6 WHERE invitation_id=?1 AND until_ms<=?2",
            &[s(id),n(now)])?,
        stmt(&c.db,"WITH window_end(ms) AS (
            SELECT COALESCE(MIN(until_ms)-1,?6) FROM family_stops_v6
            WHERE invitation_id=?1 AND revision=?2 AND until_ms BETWEEN ?6-60000 AND ?6)
          INSERT INTO family_streams_v6(invitation_id,revision,key_hash,started_ms,requested_ms,until_ms)
          SELECT i.id,g.revision,?3,?4,?5,w.ms
          FROM family_invitations_v2 i JOIN family_permissions_v3 g ON g.invitation_id=i.id
          JOIN pilgrim_trips t ON t.booking_id=i.booking_id CROSS JOIN window_end w
          WHERE i.id=?1 AND i.owner_id=?7 AND i.state='active' AND g.revision=?2
            AND g.paused=0 AND g.deadline_ms>=w.ms AND w.ms>?4 AND i.changed_ms<=?4 AND g.edited_ms<=?4
            AND t.status='in_trip' AND t.completed_at IS NULL
            AND NOT EXISTS(SELECT 1 FROM family_stops_v6 WHERE invitation_id=?1 AND revision=?2 AND key_hash=?3)
          ON CONFLICT(invitation_id) DO NOTHING",
          &[s(id),n(version),s(&hash),n(now),n(requested),n(end),n(c.account)])?,
        stmt(&c.db,"SELECT until_ms FROM family_streams_v6 WHERE invitation_id=?1 AND revision=?2
            AND key_hash=?3 AND requested_ms=?4 AND until_ms>?5",
            &[s(id),n(version),s(&hash),n(requested),n(now)])?,
    ];
    let results = c.db.batch(commands).await?;
    let active = results[2].results::<Value>()?;
    let Some(stream) = active.first() else {
        return fail(409, CHANGED);
    };
    Response::from_json(&json!({"ok":true,"locationUntil":integer(stream,"until_ms").min(end)}))
}

async fn stop(c: &Context, row: &Value, body: &Value) -> Result<Response> {
    let key = field(body, "requestKey");
    let Some(version) = body["revision"].as_i64().filter(|v| *v > 0) else {
        return fail(400, BAD);
    };
    let id = field(row, "id");
    let mut deadline = timestamp(body, "until");
    let by_key = !body["requestKey"].is_null();
    if (by_key && !code(key)) || (!by_key && deadline.is_none()) {
        return fail(400, BAD);
    }
    if version != integer(row, "revision") || presentation::state(c, row) != "active" {
        // An edit or withdrawal already removed the previous stream. A stale
        // queued stop must never be applied to a different grant revision.
        return success();
    }
    if !by_key && deadline.is_some_and(|end| end < integer(row, "stream_until")) {
        // A booking shortened upstream can clip the deadline visible on a
        // second phone. Resolve only that exceptional mismatch, keeping the
        // common key-based stop independent of the booking database.
        if let Some(data) = trip(c, c.account, field(row, "booking_id")).await? {
            if deadline == Some(until(row, &data)) {
                deadline = Some(integer(row, "stream_until"));
            }
        }
    }
    let hash = if by_key {
        session_hash(id, key)
    } else {
        String::new()
    };
    let mut commands = vec![stmt(
        &c.db,
        "DELETE FROM family_streams_v6 WHERE invitation_id=?1
        AND revision=?2 AND ((?3<>'' AND key_hash=?3) OR (?3='' AND until_ms=?4))
        AND EXISTS(SELECT 1 FROM family_invitations_v2 i WHERE i.id=?1 AND i.owner_id=?5)",
        &[
            s(id),
            n(version),
            s(&hash),
            n(deadline.unwrap_or_default()),
            n(c.account),
        ],
    )?];
    if by_key {
        commands.push(stmt(
            &c.db,
            "INSERT OR IGNORE INTO family_stops_v6
            (invitation_id,revision,key_hash,stopped_ms,expires_ms)
            SELECT i.id,g.revision,?3,?4,?5 FROM family_invitations_v2 i
            JOIN family_permissions_v3 g ON g.invitation_id=i.id
            WHERE i.id=?1 AND g.revision=?2 AND i.owner_id=?6 AND i.state='active' AND g.paused=0",
            &[
                s(id),
                n(version),
                s(&hash),
                n(c.now),
                n(c.now + DAY + 60_000),
                n(c.account),
            ],
        )?);
    }
    c.db.batch(commands).await?;
    success()
}

async fn ask(c: &Context, row: &Value, data: &Value, kind: &str) -> Result<Response> {
    // Authorization and the per-grant cooldown are tested in the same write.
    // Replaying on another installation cannot reset the 5-minute interval.
    let now = js_sys::Date::now() as i64;
    let expiry = until(row, data).min(now + 1_800_000);
    if expiry <= now {
        return fail(403, DENIED);
    }
    let sql = format!(
        "INSERT INTO family_requests_v6(invitation_id,revision,kind,at_ms,expires_ms)
        SELECT i.id,g.revision,?7,?3,?8 FROM family_invitations_v2 i
        JOIN family_permissions_v3 g ON g.invitation_id=i.id
        JOIN pilgrim_trips t ON t.booking_id=i.booking_id
        WHERE i.id=?4 AND i.observer_id=?5 AND g.revision=?6 AND i.state='active'
          AND g.paused=0 AND g.deadline_ms>?3 AND g.edited_ms<=?3 AND i.changed_ms<=?3
          AND t.status='in_trip' AND t.completed_at IS NULL AND {}
        ON CONFLICT(invitation_id,kind) DO UPDATE SET at_ms=excluded.at_ms,
            expires_ms=excluded.expires_ms,answered=0,revision=excluded.revision
        WHERE family_requests_v6.at_ms<=excluded.at_ms-300000 RETURNING at_ms",
        presentation::AUTH
    );
    let id = field(row, "id");
    let result = one(
        &c.db,
        &sql,
        &[
            n(c.account),
            s(&c.device),
            n(now),
            s(id),
            s(&c.observer),
            n(integer(row, "revision")),
            s(kind),
            n(expiry),
        ],
    )
    .await?;
    if result.is_some() {
        return success();
    }
    let Some(latest) = presentation::for_recipient(c, id, &c.observer).await? else {
        return fail(403, DENIED);
    };
    if integer(row, "revision") != integer(&latest, "revision")
        || !in_trip(c, &latest, data)
        || presentation::state(c, &latest) != "active"
    {
        return fail(409, CHANGED);
    }
    fail(429, "RATE_LIMITED")
}

/// Authorize at the actual read so a stop that erases a stream also erases
/// any history a concurrent request might otherwise return. Use at most
/// 1,440 ordered samples over the full window, not just its last few hours.
pub(super) async fn history(c: &Context, row: &Value, data: &Value, g: &Grant) -> Result<Response> {
    let now = js_sys::Date::now() as i64;
    if !g.has("history") || g.location_paused || !in_trip(c, row, data) || now >= until(row, data) {
        return fail(403, DENIED);
    }
    let sql = format!(
        "WITH sampled AS (
        SELECT l.latitude,l.longitude,l.accuracy_m,l.measured_ms,l.expires_ms AS point_expiry,
          NTILE(1440) OVER (ORDER BY l.measured_ms DESC) AS part
        FROM family_invitations_v2 i JOIN pilgrim_trips t ON t.booking_id=i.booking_id
        JOIN family_permissions_v3 g ON g.invitation_id=i.id
        JOIN family_points_v3 l ON l.invitation_id=i.id AND l.revision=g.revision
        WHERE i.id=?4 AND i.observer_id=?5 AND i.state='active' AND g.revision=?6 AND g.paused=0
          AND g.deadline_ms>?3 AND t.status='in_trip' AND t.completed_at IS NULL
          AND l.expires_ms>?3 AND l.measured_ms>?3-86400000 AND {})
        SELECT latitude,longitude,accuracy_m,MAX(measured_ms) measured_ms,point_expiry
        FROM sampled GROUP BY part ORDER BY measured_ms",
        presentation::AUTH
    );
    let values = rows(
        &c.db,
        &sql,
        &[
            n(c.account),
            s(&c.device),
            n(now),
            s(field(row, "id")),
            s(&c.observer),
            n(integer(row, "revision")),
        ],
    )
    .await?;
    let points: Vec<_> = values
        .iter()
        .filter_map(|x| policy::point(x, g, now))
        .collect();
    Response::from_json(&json!({"ok":true,"history":points}))
}
