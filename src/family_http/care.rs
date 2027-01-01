//! General Care requests are submitted by the viewer in their own name.
//! Never provision a passenger chat session. No booking data is copied into the
//! request: staff can resolve an opt-in context while this same grant is valid.
use super::*;
use policy::{Grant, CHANGED, DENIED};
use std::collections::HashMap;

const LINKS: &str = "CREATE TABLE IF NOT EXISTS family_care_context_v4 (
    request_id TEXT PRIMARY KEY REFERENCES iumrah_care_package_requests(id) ON DELETE CASCADE,
    invitation_id TEXT NOT NULL REFERENCES family_invitations_v2(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL, created_ms INTEGER NOT NULL,
    show_name INTEGER NOT NULL, show_status INTEGER NOT NULL, show_dates INTEGER NOT NULL
)";

const INSERT: &str = "INSERT OR IGNORE INTO iumrah_care_package_requests (
    id,request_type,status,source,locale,contact_name,contact_phone,origin_code,timing_mode,
    adults,children,infants,rooms,scope,priority,hotel_class,transfer_preference,
    direct_flights_preferred,checked_baggage_preferred,include_ziyarat,include_esim,
    guide_preference,notes,payload_json,created_at,response_due_at,updated_at)
    SELECT ?1,'FAMILY_CARE','CARE_REQUEST','ios_family',?2,?3,?4,'','',
        0,0,0,0,'family','','0','',0,0,0,0,'',?5,?6,?7,?8,?7
    FROM family_invitations_v2 i
    JOIN family_permissions_v3 g ON g.invitation_id=i.id
    JOIN family_observers_v2 o ON o.id=i.observer_id
    JOIN pilgrim_trips t ON t.booking_id=i.booking_id
    WHERE i.id=?9 AND i.observer_id=?10 AND i.state='active' AND g.revision=?11 AND g.paused=0
        AND (g.deadline_ms IS NULL OR g.deadline_ms>?12)
        AND t.status IN ('booking_confirmed','ready_to_travel','in_trip') AND t.completed_at IS NULL
        AND NOT EXISTS(SELECT 1 FROM booking_tombstones d WHERE d.booking_id=t.booking_id)
        AND ((g.member_ms=0 AND t.pilgrim_id=i.owner_id) OR (g.member_ms>0 AND EXISTS(
            SELECT 1 FROM family_participants_v3 m WHERE m.booking_id=t.booking_id
            AND m.booking_owner_id=t.pilgrim_id AND m.participant_id=i.owner_id AND m.verified_ms=g.member_ms)))
        AND ((?13>0 AND o.account_id=?13) OR (?13=0 AND o.account_id IS NULL AND EXISTS(
            SELECT 1 FROM family_devices_v2 d WHERE d.observer_id=o.id
            AND d.token_hash=?14 AND d.upgraded_ms IS NULL AND d.expires_ms>?12)))
        AND NOT EXISTS(SELECT 1 FROM family_care_context_v4 c
            WHERE c.invitation_id=i.id AND c.created_ms>?12-3600000 LIMIT 1 OFFSET 5)";

// Called exclusively after authenticating the operator on the existing Care route.
const STAFF_LINKS: &str = "SELECT f.request_id,f.show_name,f.show_status,f.show_dates,
    i.booking_id,p.first_name,g.deadline_ms,g.revision,g.paused,g.policy_json,g.member_ms
    FROM family_care_context_v4 f JOIN family_invitations_v2 i ON i.id=f.invitation_id
    JOIN family_permissions_v3 g ON g.invitation_id=i.id AND g.revision=f.revision
    JOIN pilgrims p ON i.owner_id=p.id JOIN pilgrim_trips t ON t.booking_id=i.booking_id
    WHERE f.request_id IN (SELECT value FROM json_each(?1))
    AND i.state='active' AND g.paused=0 AND (g.deadline_ms IS NULL OR g.deadline_ms>?2)
    AND t.status IN ('booking_confirmed','ready_to_travel','in_trip') AND t.completed_at IS NULL
    AND NOT EXISTS(SELECT 1 FROM booking_tombstones d WHERE d.booking_id=t.booking_id)
    AND ((g.member_ms=0 AND t.pilgrim_id=i.owner_id) OR (g.member_ms>0 AND EXISTS(
        SELECT 1 FROM family_participants_v3 m WHERE m.booking_id=t.booking_id
        AND m.booking_owner_id=t.pilgrim_id AND m.participant_id=i.owner_id AND m.verified_ms=g.member_ms)))";

fn clean(v: &Value, limit: usize, multiline: bool) -> Option<&str> {
    let text = v.as_str()?.trim();
    if text.chars().count() > limit
        || text.chars().any(|c| {
            (c.is_control() && !(multiline && c == '\n'))
                || matches!(c as u32,0x2028..=0x202e|0x2066..=0x2069)
        })
    {
        return None;
    }
    Some(text)
}

fn contact(v: &str) -> Option<String> {
    if v.is_empty() {
        return Some(String::new());
    }
    if v.contains('@') {
        if v.contains(['<', '>', '"', '\\']) {
            return None;
        }
        return normalize_email(v);
    }
    let digits = v.strip_prefix('+')?;
    if !(8..=15).contains(&digits.len())
        || digits.starts_with('0')
        || !digits.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some(v.to_owned())
}

pub(super) async fn submit(c: &Context, body: &Value) -> Result<Response> {
    let id = field(body, "id");
    let input = &body["care"];
    let lang = field(input, "language");
    let key = field(input, "requestKey");
    if !code(id)
        || !code(key)
        || !matches!(
            lang,
            "ru" | "en" | "ar" | "tr" | "id" | "ms" | "uz" | "uz-cyrl"
        )
        || !input.as_object().is_some_and(|obj| {
            obj.keys().all(|name| {
                matches!(
                    name.as_str(),
                    "requestKey"
                        | "language"
                        | "name"
                        | "contact"
                        | "message"
                        | "shareName"
                        | "shareStatus"
                        | "shareDates"
                )
            })
        })
    {
        return fail(400, BAD);
    }
    let (
        Some(name),
        Some(reply),
        Some(message),
        Some(share_name),
        Some(share_status),
        Some(share_dates),
    ) = (
        clean(&input["name"], 60, false),
        clean(&input["contact"], 180, false).and_then(contact),
        clean(&input["message"], 600, true),
        input["shareName"].as_bool(),
        input["shareStatus"].as_bool(),
        input["shareDates"].as_bool(),
    )
    else {
        return fail(400, BAD);
    };
    if name.is_empty() || message.is_empty() {
        return fail(400, BAD);
    }
    if c.observer.is_empty() {
        return fail(403, "WRONG_RECIPIENT");
    }
    let Some(initial) = presentation::for_recipient(c, id, &c.observer).await? else {
        return fail(403, "WRONG_RECIPIENT");
    };
    if presentation::state(c, &initial) != "active" || integer(&initial, "paused") != 0 {
        return fail(403, DENIED);
    }
    let booking = field(&initial, "booking_id");
    let Some(data) = one(
        &c.bookings,
        "SELECT upper(status) status,start_date,end_date FROM bookings WHERE id=?1",
        &[s(booking)],
    )
    .await?
    else {
        return fail(410, "TRIP_UNAVAILABLE");
    };
    if !presentation::safe_trip(&data, c.now) {
        return fail(410, "TRIP_UNAVAILABLE");
    }
    let Some(row) = presentation::for_recipient(c, id, &c.observer).await? else {
        return fail(403, "WRONG_RECIPIENT");
    };
    if booking != field(&row, "booking_id") || !policy::revision_matches(&row, body, true) {
        return fail(409, CHANGED);
    }
    let Some(grant) = Grant::read(&row) else {
        return fail(403, DENIED);
    };
    if presentation::state(c, &row) != "active"
        || integer(&row, "paused") != 0
        || policy::until(&row, &data) <= c.now
        || (share_status && !grant.has("status"))
        || (share_dates && !grant.has("route"))
    {
        return fail(403, DENIED);
    }
    crate::care_http::schema(&c.db).await?;
    c.db.prepare(LINKS).run().await?;
    c.db.prepare("CREATE INDEX IF NOT EXISTS family_care_limit_v4 ON family_care_context_v4(invitation_id,created_ms)").run().await?;
    let created = crate::care_http::date(c.now as f64)?;
    let due = crate::care_http::date((c.now + 7200000) as f64)?;
    let request = crate::care_http::request_id(&created)?;
    let nonce = digest("care", &format!("{id}:{key}"));
    let proof = digest(
        "care-body",
        &json!([
            id,
            integer(&row, "revision"),
            name,
            reply,
            message,
            lang,
            share_name,
            share_status,
            share_dates
        ])
        .to_string(),
    );
    let email = if reply.contains('@') {
        reply.as_str()
    } else {
        ""
    };
    let phone = if email.is_empty() { reply.as_str() } else { "" };
    let payload =
        json!({"clientRequestID":nonce,"fingerprint":proof,"contactEmail":email}).to_string();
    let notes = if email.is_empty() {
        message.to_owned()
    } else {
        format!("{email}\n{message}")
    };
    let revision = integer(&row, "revision");
    let ticket = stmt(
        &c.db,
        INSERT,
        &[
            s(&request),
            s(lang),
            s(name),
            s(phone),
            s(&notes),
            s(&payload),
            s(&created),
            s(&due),
            s(id),
            s(&c.observer),
            n(revision),
            n(c.now),
            n(c.account),
            s(&c.device),
        ],
    )?;
    let link = stmt(
        &c.db,
        "INSERT OR IGNORE INTO family_care_context_v4
        (request_id,invitation_id,revision,created_ms,show_name,show_status,show_dates)
        SELECT id,?2,?3,?4,?5,?6,?7 FROM iumrah_care_package_requests
        WHERE id=?1 AND source='ios_family' AND payload_json=?8",
        &[
            s(&request),
            s(id),
            n(revision),
            n(c.now),
            n(share_name as i64),
            n(share_status as i64),
            n(share_dates as i64),
            s(&payload),
        ],
    )?;
    c.db.batch(vec![ticket, link]).await?;
    let Some(stored) = one(&c.db, crate::care_http::EXISTING, &[s(&nonce)]).await? else {
        let count=one(&c.db,"SELECT count(*) AS total FROM family_care_context_v4 WHERE invitation_id=?1 AND created_ms>?2",
            &[s(id),n(c.now-3600000)]).await?;
        return if count.is_some_and(|v| integer(&v, "total") >= 6) {
            fail(429, "RATE_LIMITED")
        } else {
            fail(409, CHANGED)
        };
    };
    if field(&stored, "payload_json") != payload || field(&stored, "source") != "ios_family" {
        return fail(409, CHANGED);
    }
    success()
}

pub(crate) async fn attach_staff(env: &Env, db: &D1Database, requests: &mut [Value]) -> Result<()> {
    let ids: Vec<_> = requests
        .iter()
        .filter(|r| field(r, "source") == "ios_family" && field(r, "request_type") == "FAMILY_CARE")
        .map(|r| field(r, "id"))
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let args = s(&json!(ids).to_string());
    let now = js_sys::Date::now() as i64;
    let links = rows(db, STAFF_LINKS, &[args.clone(), n(now)]).await?;
    if links.is_empty() {
        return Ok(());
    }
    let bookings = env.d1("BOOKINGS_DB")?;
    let keys: Vec<_> = links.iter().map(|r| field(r, "booking_id")).collect();
    let data = rows(
        &bookings,
        "SELECT id, upper(status) status,start_date,end_date FROM bookings
        WHERE id IN (SELECT value FROM json_each(?1))",
        &[s(&json!(keys).to_string())],
    )
    .await?;
    let by_booking: HashMap<_, _> = data.iter().map(|r| (field(r, "id"), r)).collect();
    let checked = js_sys::Date::now() as i64;
    let granted = rows(db, STAFF_LINKS, &[args, n(checked)]).await?;
    let links_by_id: HashMap<_, _> = granted
        .iter()
        .map(|r| (field(r, "request_id"), r))
        .collect();
    for request in requests.iter_mut() {
        let Some(link) = links_by_id.get(field(request, "id")) else {
            continue;
        };
        let Some(data) = by_booking.get(field(link, "booking_id")) else {
            continue;
        };
        let Some(grant) = Grant::read(link) else {
            continue;
        };
        if !presentation::safe_trip(data, checked) || policy::until(link, data) <= checked {
            continue;
        }
        let mut context = json!({});
        if integer(link, "show_name") == 1 {
            let name = presentation::first_name(link);
            if !name.is_empty() {
                context["name"] = json!(name)
            }
        }
        if grant.has("status") && integer(link, "show_status") == 1 {
            context["status"] = data["status"].clone()
        }
        if grant.has("route") && integer(link, "show_dates") == 1 {
            context["startDate"] = data["start_date"].clone();
            context["endDate"] = data["end_date"].clone();
        }
        if context.as_object().is_some_and(|obj| !obj.is_empty()) {
            request["familyContext"] = context
        }
    }
    Ok(())
}
