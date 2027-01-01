//! A policy has one author, one booking, one recipient and one clock. Unknown
//! values are rejected on both ingress and read. Only the original v2 ISSUE
//! request (no access key at all) may choose the compatibility default.
use super::*;

pub(super) const INVALID: &str = "INVALID_ACCESS";
pub(super) const CHANGED: &str = "ACCESS_CHANGED";
pub(super) const DENIED: &str = "ACCESS_DENIED";
const RIGHTS: &[&str] = &[
    "status",
    "route",
    "pastEvents",
    "nextEvents",
    "flights",
    "hotels",
    "transfers",
    "guide",
    "extras",
    "total",
    "breakdown",
    "location",
    "refreshLocation",
    "history",
    "battery",
    "arrivals",
    "signals",
    "checkIn",
    "call",
    "message",
    "notifications",
    "saveTemplate",
    "repeatTrip",
    "summary",
    "sharedTrip",
];
const DEPENDENTS: &[&str] = &["refreshLocation", "history", "battery", "arrivals"];
#[derive(PartialEq)]
pub(super) struct Grant {
    pub(super) rights: Vec<String>,
    duration: String,
    pub(super) location_paused: bool,
}

impl Grant {
    fn parse(v: &Value) -> Option<Self> {
        if v.as_object()?
            .keys()
            .any(|k| !matches!(k.as_str(), "rights" | "duration" | "locationPaused"))
        {
            return None;
        }
        let values = v["rights"].as_array()?;
        if values.is_empty() || values.len() > RIGHTS.len() {
            return None;
        }
        let mut rights = Vec::with_capacity(values.len());
        for &name in RIGHTS {
            if values.iter().any(|v| v.as_str() == Some(name)) {
                rights.push(name.to_owned())
            }
        }
        // This rejects duplicate, ill-typed or unknown rights instead of
        // silently normalizing them into a different set.
        if values.len() != rights.len() {
            return None;
        }
        let duration = field(v, "duration");
        if !matches!(duration, "day" | "week" | "trip") {
            return None;
        }
        let location_paused = match v.get("locationPaused") {
            Some(x) => x.as_bool()?,
            None => false,
        };
        let grant = Self {
            rights,
            duration: duration.to_owned(),
            location_paused,
        };
        if !grant.has("location") && (location_paused || DEPENDENTS.iter().any(|x| grant.has(x))) {
            return None;
        }
        Some(grant)
    }
    pub(super) fn issue(body: &Value) -> Option<Self> {
        if let Some(v) = body.get("access") {
            Self::parse(v)
        } else {
            Some(Self {
                rights: vec!["status".into(), "route".into()],
                duration: "trip".into(),
                location_paused: false,
            })
        }
    }
    pub(super) fn read(row: &Value) -> Option<Self> {
        if integer(row, "revision") <= 0
            || !matches!(
                row["paused"]
                    .as_i64()
                    .or_else(|| row["paused"].as_f64().map(|x| x as i64)),
                Some(0 | 1)
            )
        {
            return None;
        }
        let v = serde_json::from_str::<Value>(field(row, "policy_json")).ok()?;
        let g = Self::parse(&v)?;
        if !g.permits_scope(integer(row, "member_ms")) {
            return None;
        }
        if integer(row, "deadline_ms") <= 0
            && !(row["deadline_ms"].is_null() && g.duration == "trip")
        {
            return None;
        }
        Some(g)
    }
    pub(super) fn permits_scope(&self, member: i64) -> bool {
        member == 0
            || (member > 0
                && self.rights.iter().all(|x| {
                    matches!(
                        x.as_str(),
                        "location"
                            | "refreshLocation"
                            | "history"
                            | "battery"
                            | "arrivals"
                            | "signals"
                            | "sharedTrip"
                            | "checkIn"
                            | "call"
                            | "message"
                            | "notifications"
                    )
                }))
    }
    pub(super) fn json(&self) -> Value {
        json!({"rights":self.rights,"duration":self.duration,"locationPaused":self.location_paused})
    }
    pub(super) fn has(&self, name: &str) -> bool {
        self.rights.iter().any(|r| r == name)
    }
    pub(super) fn deadline(&self, now: i64, data: &Value) -> i64 {
        let end = trip_end(data);
        match self.duration.as_str() {
            "day" => end.min(now + DAY),
            "week" => end.min(now + 7 * DAY),
            _ => end,
        }
    }
    pub(super) fn standard(&self) -> bool {
        self.duration == "trip" && self.rights == ["status", "route"]
    }
}

pub(super) fn label(body: &Value) -> Option<Option<String>> {
    match body.get("label") {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(text)) => {
            let t = text.trim();
            if t.is_empty() {
                return Some(None);
            }
            if t.chars().count() > 40
                || t.chars().any(|ch| {
                    ch.is_control() || matches!(ch as u32,0x2028..=0x202e|0x2066..=0x2069)
                })
            {
                return None;
            }
            Some(Some(t.to_owned()))
        }
        _ => None,
    }
}

pub(super) fn trip_end(data: &Value) -> i64 {
    js_sys::Date::parse(&format!("{}T23:59:59.999+03:00", field(data, "end_date"))) as i64
}
pub(super) fn until(row: &Value, data: &Value) -> i64 {
    let end = trip_end(data);
    if row["deadline_ms"].is_null() {
        end
    } else {
        end.min(integer(row, "deadline_ms"))
    }
}
pub(super) fn revision_matches(row: &Value, body: &Value, required: bool) -> bool {
    match body.get("revision") {
        Some(v) => v.as_i64() == Some(integer(row, "revision")),
        None => !required,
    }
}

pub(super) async fn update(
    c: &Context,
    body: &Value,
    row: &Value,
    data: &Value,
) -> Result<Response> {
    let Some(original) = Grant::read(row) else {
        return fail(410, "INVITE_UNAVAILABLE");
    };
    if !matches!(presentation::state(c, row), "issued" | "pending" | "active")
        || until(row, data) <= c.now
    {
        return fail(410, "INVITE_EXPIRED");
    }
    if !revision_matches(row, body, true) {
        return fail(409, CHANGED);
    }
    let (Some(grant), Some(paused), Some(label)) = (
        Grant::parse(&body["access"]),
        body["paused"].as_bool(),
        label(body),
    ) else {
        return fail(400, INVALID);
    };
    if !grant.permits_scope(integer(row, "member_ms")) {
        return fail(403, "OWNER_REQUIRED");
    }
    let deadline = if original.duration == grant.duration {
        until(row, data)
    } else {
        grant.deadline(c.now, data)
    };
    let ident = field(row, "id");
    // Compare-and-swap is the linearization point for every edit and pause.
    // The database trigger erases prior points in this same statement.
    let result = one(
        &c.db,
        "UPDATE family_permissions_v3 SET policy_json=?1,label=?2,paused=?3,deadline_ms=?4,
        revision=revision+1,edited_ms=?5 WHERE invitation_id=?6 AND revision=?7
        AND (deadline_ms IS NULL OR deadline_ms>?5)
        AND EXISTS(SELECT 1 FROM family_invitations_v2 i WHERE i.id=?6 AND i.owner_id=?8
            AND (i.state='active' OR (i.state IN ('issued','pending') AND i.expires_ms>?5)))
        RETURNING revision",
        &[
            s(&grant.json().to_string()),
            nullable(label.as_deref()),
            n(paused as i64),
            n(deadline),
            n(c.now),
            s(ident),
            n(integer(row, "revision")),
            n(c.account),
        ],
    )
    .await?;
    let Some(new) = result else {
        return fail(409, CHANGED);
    };
    let Some(updated) = lookup(c, false, ident).await? else {
        return fail(410, "INVITE_UNAVAILABLE");
    };
    if integer(&new, "revision") != integer(&updated, "revision")
        || !matches!(
            presentation::state(c, &updated),
            "issued" | "pending" | "active"
        )
    {
        return fail(409, CHANGED);
    }
    Response::from_json(&json!({"ok":true,"item":item(c,&updated,true,false,Some(data))}))
}

pub(super) fn in_trip(c: &Context, row: &Value, data: &Value) -> bool {
    field(row, "trip_phase") == "in_trip"
        && field(data, "status") == "IN_TRIP"
        && js_sys::Date::parse(&format!("{}T00:00:00+03:00", field(data, "start_date")))
            <= c.now as f64
        && c.now < until(row, data)
}

pub(super) fn point(row: &Value, g: &Grant, now: i64) -> Option<Value> {
    if !g.has("location")
        || g.location_paused
        || integer(row, "point_expiry") <= now
        || integer(row, "measured_ms") > now + 10000
        || integer(row, "measured_ms") < now - DAY
    {
        return None;
    }
    let (lat, lon, accuracy) = (
        row["latitude"].as_f64()?,
        row["longitude"].as_f64()?,
        row["accuracy_m"].as_f64()?,
    );
    if lat.abs() > 90. || lon.abs() > 180. || !(0.0..=100_000.).contains(&accuracy) {
        return None;
    }
    let mut position = json!({"latitude":lat,"longitude":lon,"accuracyMeters":accuracy,"measuredAt":row["measured_ms"]});
    if g.has("battery") && !row["battery"].is_null() {
        position["batteryPercent"] = row["battery"].clone()
    }
    Some(position)
}

pub(super) async fn position(
    c: &Context,
    body: &Value,
    row: &Value,
    data: &Value,
) -> Result<Response> {
    let Some(g) = Grant::read(row) else {
        return fail(403, DENIED);
    };
    if !revision_matches(row, body, true) {
        return fail(409, CHANGED);
    }
    if presentation::state(c, row) != "active"
        || integer(row, "paused") != 0
        || !g.has("location")
        || g.location_paused
        || !in_trip(c, row, data)
    {
        return fail(403, DENIED);
    }
    let (Some(lat), Some(lon), Some(accuracy), Some(timestamp)) = (
        body["latitude"].as_f64(),
        body["longitude"].as_f64(),
        body["accuracyMeters"].as_f64(),
        body["measuredAt"].as_f64(),
    ) else {
        return fail(400, BAD);
    };
    let measured = timestamp as i64;
    let now = js_sys::Date::now() as i64;
    if !c.device.is_empty() {
        return fail(400, BAD);
    }
    let previous = field(row, "stream_hash");
    let retire = !previous.is_empty() && integer(row, "stream_until") <= now;
    let stream = if retire { "" } else { previous };
    let mut expires = until(row, data).min(measured.saturating_add(DAY));
    if let Some(value) = body.get("requestKey") {
        let Some(key) = value.as_str().filter(|k| code(k)) else {
            return fail(400, BAD);
        };
        if stream.is_empty() || !secret_eq(stream, &locator::session_hash(field(row, "id"), key)) {
            return fail(409, CHANGED);
        }
    }
    if !stream.is_empty() {
        expires = expires.min(integer(row, "stream_until"));
        if measured < integer(row, "stream_start") || now >= expires {
            return fail(409, CHANGED);
        }
    }
    if now >= until(row, data) {
        return fail(403, DENIED);
    }
    if lat.abs() > 90.
        || lon.abs() > 180.
        || !(0.0..=100_000.).contains(&accuracy)
        || measured
            < (c.now - 300_000)
                .max(integer(row, "edited_ms"))
                .max(integer(row, "changed_ms"))
        || measured > c.now + 10_000
        || measured >= expires
    {
        return fail(400, BAD);
    }
    let battery = match body.get("batteryPercent") {
        None | Some(Value::Null) => JsValue::NULL,
        Some(_) if !g.has("battery") => return fail(403, DENIED),
        Some(v) => match v.as_i64() {
            Some(x @ 0..=100) => n(x),
            _ => return fail(400, BAD),
        },
    };
    let ident = field(row, "id");
    // A delayed measurement cannot recreate a closed session or cross an
    // edit. A one-shot arriving during a stream shares its shorter lifetime.
    let hits = places::proximity(data, &g, now, lat, lon, accuracy);
    let mut commands = Vec::new();
    if retire {
        // A new, explicitly requested one-shot must work immediately after
        // natural expiry even if the scheduled sweep has not run yet.
        commands.push(stmt(
            &c.db,
            "DELETE FROM family_streams_v6 WHERE invitation_id=?1 AND revision=?2
              AND key_hash=?3 AND until_ms<=?4",
            &[s(ident), n(integer(row, "revision")), s(previous), n(now)],
        )?);
    }
    let inserted = commands.len();
    commands.push(stmt(
        &c.db,
        "INSERT INTO family_points_v3
      (invitation_id,revision,measured_ms,expires_ms,latitude,longitude,accuracy_m,battery)
      SELECT ?1,?2,?3,?4,?5,?6,?7,?8
      FROM family_invitations_v2 i JOIN family_permissions_v3 g ON g.invitation_id=i.id
      JOIN pilgrim_trips t ON t.booking_id=i.booking_id
      LEFT JOIN family_streams_v6 x ON x.invitation_id=i.id AND x.revision=g.revision
      WHERE i.id=?1 AND i.owner_id=?9 AND i.state='active' AND g.revision=?2 AND g.paused=0
        AND g.deadline_ms>?10 AND t.status='in_trip' AND t.completed_at IS NULL
        AND coalesce(x.key_hash,'')=?11 AND (x.key_hash IS NULL OR x.until_ms>?10)
        AND NOT EXISTS(SELECT 1 FROM family_stops_v6 WHERE invitation_id=?1 AND revision=?2
            AND until_ms IS NOT NULL AND stopped_ms>?3)
        AND NOT EXISTS(SELECT 1 FROM family_points_v3 WHERE invitation_id=?1 AND measured_ms>=?3)
      RETURNING measured_ms",
        &[
            s(ident),
            n(integer(row, "revision")),
            n(measured),
            n(expires),
            JsValue::from_f64(lat),
            JsValue::from_f64(lon),
            JsValue::from_f64(accuracy),
            battery,
            n(c.account),
            n(now),
            s(stream),
        ],
    )?);
    if !hits.is_empty() {
        // A single D1 transaction stores the point and its authorized proximity
        // observations. Keep the first observation on repeated stationary fixes.
        commands.push(stmt(&c.db,
            "INSERT INTO family_arrivals_v6(invitation_id,revision,kind,code,place_hash,at_ms,expires_ms)
                SELECT ?1,?2,json_extract(value,'$.kind'),json_extract(value,'$.code'),
                       json_extract(value,'$.hash'),?3,?4 FROM json_each(?5)
                WHERE changes()=1 AND EXISTS(SELECT 1 FROM family_points_v3
                    WHERE invitation_id=?1 AND revision=?2 AND measured_ms=?3
                      AND latitude=?6 AND longitude=?7 AND accuracy_m=?8)
                ON CONFLICT(invitation_id,kind,code) DO UPDATE SET
                   place_hash=excluded.place_hash,at_ms=excluded.at_ms,expires_ms=excluded.expires_ms,
                   revision=excluded.revision
                WHERE family_arrivals_v6.place_hash<>excluded.place_hash OR family_arrivals_v6.expires_ms<=excluded.at_ms",
            &[s(ident),n(integer(row,"revision")),n(measured),n(expires),s(&json!(hits).to_string()),
                JsValue::from_f64(lat),JsValue::from_f64(lon),JsValue::from_f64(accuracy)])?);
    }
    let result = c.db.batch(commands).await?;
    if result[inserted].results::<Value>()?.is_empty() {
        return fail(409, CHANGED);
    }
    success()
}

// These actions never accept a booking key or a recipient-provided permission set.
// Re-read the grant AFTER fetching the itinerary so a concurrent edit wins.
pub(super) async fn extra(c: &Context, body: &Value) -> Result<Response> {
    let id = field(body, "id");
    let action = field(body, "action");
    if !code(id) {
        return fail(400, BAD);
    }
    if action == "history" && !c.device.is_empty() && c.account > 0 {
        return fail(400, BAD);
    }
    let export_right = if action == "template" {
        // A request names one specific operation on *this* consent version.
        // The recipient cannot supply an alternate policy or editable fields.
        if body.as_object().is_none_or(|v| {
            v.keys()
                .any(|k| !matches!(k.as_str(), "action" | "id" | "purpose" | "revision"))
        }) {
            return fail(400, BAD);
        }
        if !c.device.is_empty() && c.account > 0 {
            return fail(400, BAD);
        }
        match field(body, "purpose") {
            "save" => Some("saveTemplate"),
            "repeat" => Some("repeatTrip"),
            _ => return fail(400, BAD),
        }
    } else {
        None
    };
    if c.observer.is_empty() {
        return fail(403, "WRONG_RECIPIENT");
    }
    let Some(initial) = lookup(c, false, id).await? else {
        return fail(404, "INVITE_UNAVAILABLE");
    };
    if field(&initial, "observer_id") != c.observer {
        return fail(403, "WRONG_RECIPIENT");
    }
    let Some(data) = trip(
        c,
        integer(&initial, "owner_id"),
        field(&initial, "booking_id"),
    )
    .await?
    else {
        return fail(410, "TRIP_UNAVAILABLE");
    };
    let Some(r) = presentation::for_recipient(c, id, &c.observer).await? else {
        return fail(403, "WRONG_RECIPIENT");
    };
    if !revision_matches(&r, body, export_right.is_some())
        || field(&r, "booking_id") != field(&initial, "booking_id")
        || integer(&r, "owner_id") != integer(&initial, "owner_id")
    {
        return fail(409, CHANGED);
    }
    let Some(g) = Grant::read(&r) else {
        return fail(403, DENIED);
    };
    if presentation::state(c, &r) != "active"
        || integer(&r, "paused") != 0
        || until(&r, &data) <= c.now
    {
        return fail(403, DENIED);
    }
    if let Some(right) = export_right {
        // A legacy default never constituted explicit reuse consent. Individual
        // participants cannot authorize an export of the common reservation.
        if r["deadline_ms"].is_null() || integer(&r, "member_ms") != 0 || !g.has(right) {
            return fail(403, DENIED);
        }
        let template = projection::project(&data, &g.rights, c.now, "template");
        if until(&r, &data) <= js_sys::Date::now() as i64 {
            return fail(403, DENIED);
        }
        if template.as_object().is_none_or(|v| v.is_empty()) {
            return fail(422, "TEMPLATE_EMPTY");
        }
        // No server-side handle survives the export. The capability reflects
        // consent at save time and cannot authorize a later read of the trip.
        return Response::from_json(&json!({
            "ok": true, "template": template, "canRepeat": g.has("repeatTrip")
        }));
    }
    match action {
        "events" | "notifications" => {
            if !(g.has("pastEvents") || g.has("nextEvents"))
                || (action == "notifications" && !g.has("notifications"))
            {
                return fail(403, DENIED);
            }
        }
        "history" => return locator::history(c, &r, &data, &g).await,
        _ => return fail(400, BAD),
    }
    let values = projection::project(&data, &g.rights, c.now, action);
    let mut result = json!({"ok":true});
    result[action] = values;
    Response::from_json(&result)
}

/// A self-report has no GPS dependency or client-controlled timestamp. Write
/// 'clear' as a tombstone so a slower, older request cannot revive an alert.
pub(super) async fn signal(
    c: &Context,
    body: &Value,
    row: &Value,
    data: &Value,
) -> Result<Response> {
    let Some(grant) = Grant::read(row) else {
        return fail(403, DENIED);
    };
    if !revision_matches(row, body, true) {
        return fail(409, CHANGED);
    }
    if presentation::state(c, row) != "active"
        || integer(row, "paused") != 0
        || !grant.has("signals")
        || !in_trip(c, row, data)
    {
        return fail(403, DENIED);
    }
    let kind = field(body, "kind");
    if !matches!(kind, "ok" | "arrived" | "help" | "clear") {
        return fail(400, BAD);
    }
    let updated = one(
        &c.db,
        "INSERT INTO family_signals_v4(invitation_id, revision, kind, at_ms, expires_ms)
         SELECT i.id,g.revision,?1,?2,?3 FROM family_invitations_v2 i
         JOIN family_permissions_v3 g ON g.invitation_id=i.id
         JOIN pilgrim_trips t ON t.booking_id=i.booking_id
         WHERE i.id=?4 AND i.owner_id=?5 AND i.state='active' AND g.revision=?6
             AND t.status='in_trip' AND t.completed_at IS NULL
             AND g.paused=0 AND g.deadline_ms>?2 AND i.changed_ms<=?2 AND g.edited_ms<=?2
         ON CONFLICT(invitation_id) DO UPDATE SET kind=excluded.kind, at_ms=excluded.at_ms,
             expires_ms=excluded.expires_ms, revision=excluded.revision
         WHERE family_signals_v4.at_ms<excluded.at_ms
         RETURNING revision",
        &[
            s(kind),
            n(c.now),
            n(until(row, data).min(c.now + DAY)),
            s(field(row, "id")),
            n(c.account),
            n(integer(row, "revision")),
        ],
    )
    .await?;
    if updated.is_none() {
        return fail(409, CHANGED);
    }
    success()
}
