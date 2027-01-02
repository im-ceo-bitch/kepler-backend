//! Family Together has its own membership and consent domain. A QR ticket
//! confers membership only. No device, pilgrim or booking identifier is shared.
use super::*;
use policy::{CHANGED, DENIED};
use std::collections::{HashMap, HashSet};

mod actions;
mod invitations;
pub(super) mod push;

// All room writes resolve the principal inside their SQL statement. A guest
// credential losing authority between the HTTP read and the write fails closed.
const ACTOR: &str = "SELECT m.id AS me,r.id AS room,r.owner_id,r.until_ms,m.principal
    FROM family_rooms_v7 r JOIN family_members_v7 m ON m.room_id=r.id
    JOIN family_observers_v2 o ON m.principal=o.id
    JOIN pilgrim_trips t ON t.booking_id=r.booking_id AND t.pilgrim_id=r.owner_id
    WHERE r.id=?4 AND r.until_ms>?3 AND t.completed_at IS NULL
      AND t.status IN ('booking_confirmed','ready_to_travel','in_trip')
      AND NOT EXISTS(SELECT 1 FROM booking_tombstones d WHERE d.booking_id=t.booking_id)
      AND ((?1>0 AND o.account_id=?1) OR (?1=0 AND o.account_id IS NULL AND EXISTS(
        SELECT 1 FROM family_devices_v2 d WHERE d.token_hash=?2 AND d.observer_id=o.id
          AND d.upgraded_ms IS NULL AND d.expires_ms>?3)))";

fn scoped(c: &Context, room: &str, sql: &str, more: &[JsValue]) -> Result<D1PreparedStatement> {
    let mut args = vec![n(c.account), s(&c.device), n(c.now), s(room)];
    args.extend_from_slice(more);
    stmt(&c.db, &format!("WITH actor AS ({ACTOR}) {sql}"), &args)
}

// Only consult booking status and dates. Do not read any itinerary or cost data.
async fn verified(c: &Context, only: &str) -> Result<HashMap<String, i64>> {
    if c.observer.is_empty() {
        return Ok(HashMap::new());
    }
    let candidates = rows(
        &c.db,
        "SELECT r.id,r.booking_id FROM family_rooms_v7 r
        JOIN family_members_v7 m ON m.room_id=r.id
        WHERE m.principal=?1 AND r.until_ms>?2 AND (?3='' OR r.id=?3)
        ORDER BY m.joined_ms DESC LIMIT 32",
        &[s(&c.observer), n(c.now), s(only)],
    )
    .await?;
    let mut safe = HashMap::new();
    if candidates.is_empty() {
        return Ok(safe);
    }
    let ids: HashMap<_, _> = candidates
        .iter()
        .map(|r| (field(r, "booking_id"), field(r, "id")))
        .collect();
    let names = ids.keys().collect::<Vec<_>>();
    let bookings = rows(
        &c.bookings,
        "SELECT id,upper(status) status,start_date,end_date FROM bookings
        WHERE id IN (SELECT value FROM json_each(?1))",
        &[s(&json!(names).to_string())],
    )
    .await?;
    for row in bookings {
        if let Some(&room) = ids.get(field(&row, "id")) {
            if presentation::safe_trip(&row, c.now) {
                safe.insert(room.to_string(), policy::trip_end(&row));
            } else if matches!(
                field(&row, "status"),
                "CANCELLED" | "CANCELED" | "COMPLETED" | "REFUNDED" | "DELETED" | "EXPIRED"
            ) {
                stmt(&c.db, "DELETE FROM family_rooms_v7 WHERE id=?1", &[s(room)])?
                    .run()
                    .await?;
            }
        }
    }
    Ok(safe)
}
async fn project(c: &Context, safe: HashMap<String, i64>) -> Result<Vec<Value>> {
    let mut out: Vec<Value> = Vec::new();
    if safe.is_empty() {
        return Ok(out);
    }
    let rooms = safe.keys().collect::<Vec<_>>();
    let now = js_sys::Date::now() as i64;
    let entries = rows(
        &c.db,
        include_str!("together/projection.sql"),
        &[
            n(c.account),
            s(&c.device),
            n(now),
            s(&json!(rooms).to_string()),
        ],
    )
    .await?;
    for r in entries {
        let room = field(&r, "room");
        let Some(&end) = safe.get(room) else { continue };
        let until = end.min(integer(&r, "until_ms"));
        if until <= now {
            continue;
        }
        if out.last().is_none_or(|x| field(x, "id") != room) {
            let mut row =
                json!({"id":room,"owner":r["owner"],"me":r["me"],"until":until,"members":[]});
            if !r["booking"].is_null() {
                row["bookingID"] = r["booking"].clone()
            }
            if !r["label"].is_null() {
                row["meeting"] = json!({"latitude":r["lat"],"longitude":r["lon"],"label":r["label"],"at":r["meeting_at"]})
            }
            out.push(row);
        }
        let mut p = json!({"id":r["id"],"name":r["name"],"sound":integer(&r,"sound")==1});
        for (a, b) in [
            ("signal", "signal"),
            ("signal_at", "signalAt"),
            ("sound_from", "soundFrom"),
            ("sound_at", "soundAt"),
            ("nearby_from", "nearbyFrom"),
            ("nearby_at", "nearbyAt"),
        ] {
            if !r[a].is_null() {
                p[b] = r[a].clone()
            }
        }
        let sharing = integer(&r, "sharing_until").min(until);
        if sharing > now {
            p["until"] = json!(sharing);
            if !r["measured_ms"].is_null() {
                let mut point = json!({"latitude":r["latitude"],"longitude":r["longitude"],"accuracyMeters":r["accuracy_m"],"measuredAt":r["measured_ms"]});
                if !r["battery"].is_null() {
                    point["batteryPercent"] = r["battery"].clone()
                }
                p["point"] = point;
            }
        }
        out.last_mut().ok_or_else(error)?["members"]
            .as_array_mut()
            .ok_or_else(error)?
            .push(p);
    }
    Ok(out)
}
async fn reply(c: &Context, room: &str, end: i64, mut extra: Value) -> Result<Response> {
    let safe = HashMap::from([(room.to_owned(), end)]);
    let Some(data) = project(c, safe).await?.pop() else {
        return fail(403, DENIED);
    };
    extra["room"] = data;
    Response::from_json(&extra)
}
fn fields(op: &str) -> Option<&'static [&'static str]> {
    Some(match op {
        "list" => &[],
        "push" => &[
            "installation",
            "revision",
            "enabled",
            "token",
            "environment",
            "locale",
        ],
        "resolve" => &["eventID"],
        "issue" => &["bookingID", "requestKey", "adult"],
        "preview" | "status" | "cancel" => &["code"],
        "join" => &["code", "label", "adult"],
        "leave" => &["roomID"],
        "remove" | "askSound" => &["roomID", "target"],
        "meeting" => &["roomID", "latitude", "longitude", "label"],
        "signal" => &["roomID", "kind"],
        "start" => &["roomID", "requestKey", "until", "targets"],
        "position" => &[
            "roomID",
            "requestKey",
            "latitude",
            "longitude",
            "accuracyMeters",
            "measuredAt",
            "batteryPercent",
        ],
        "stop" => &["roomID", "requestKey"],
        "sound" => &["roomID", "enabled"],
        "clearSound" | "clearNearby" => &["roomID", "target", "at"],
        "peer" | "endPeer" | "askNearby" => &["roomID", "target", "peer"],
        _ => return None,
    })
}
pub(super) async fn dispatch(c: &Context, b: &Value) -> Result<Response> {
    let op = field(b, "op");
    let Some(allowed) = fields(op) else {
        return fail(400, BAD);
    };
    if (c.account != 0 && !c.device.is_empty())
        || b.as_object().is_none_or(|x| {
            x.keys()
                .any(|k| !matches!(k.as_str(), "action" | "op") && !allowed.contains(&k.as_str()))
        })
    {
        return fail(400, BAD);
    }
    match op {
        "push" => push::register(c, b).await,
        "resolve" => push::resolve(c, b).await,
        "issue" => invitations::issue(c, b).await,
        "preview" | "join" | "status" | "cancel" => invitations::redeem(c, b, op).await,
        "list" => {
            let groups = project(c, verified(c, "").await?).await?;
            Response::from_json(&json!({"ok":true,"rooms":groups}))
        }
        _ => {
            let room = field(b, "roomID");
            if !code(room) {
                return fail(400, BAD);
            }
            if c.observer.is_empty() {
                return fail(403, DENIED);
            }
            // Removal, stopping and withdrawal must work without BOOKINGS_DB.
            if matches!(op, "leave" | "remove" | "endPeer" | "stop") {
                actions::withdraw(c, b, room, op).await
            } else {
                let Some(end) = verified(c, room).await?.remove(room) else {
                    return fail(403, DENIED);
                };
                actions::run(c, b, room, op, end).await
            }
        }
    }
}
