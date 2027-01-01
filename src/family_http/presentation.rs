use super::*;
use policy::{until, Grant};
use std::collections::HashMap;

fn valid_dates(row: &Value) -> bool {
    let start = field(row, "start_date");
    let end = field(row, "end_date");
    let valid_date =
        |d: &str| d.len() == 10 && chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok();
    valid_date(start) && valid_date(end) && start <= end
}
pub(super) fn safe_trip(row: &Value, now: i64) -> bool {
    matches!(
        field(row, "status"),
        "PAID" | "BOOKING_CONFIRMED" | "DOCUMENTS_READY" | "READY_TO_TRAVEL" | "IN_TRIP"
    ) && valid_dates(row)
        && policy::trip_end(row) > now
}
pub(super) const ELIGIBLE: &str =
    "t.status IN ('booking_confirmed','ready_to_travel','in_trip') AND t.completed_at IS NULL
 AND NOT EXISTS (SELECT 1 FROM booking_tombstones d WHERE d.booking_id=t.booking_id)";
pub(super) async fn trip(c: &Context, subject: i64, booking: &str) -> Result<Option<Value>> {
    let sql = format!(
        "SELECT CASE WHEN t.pilgrim_id=?1 THEN 0 ELSE m.verified_ms END member_ms
        FROM pilgrim_trips t LEFT JOIN family_participants_v3 m ON m.booking_id=t.booking_id
          AND m.booking_owner_id=t.pilgrim_id AND m.participant_id=?1 AND m.verified_ms<=?3
        WHERE (t.pilgrim_id=?1 OR m.participant_id IS NOT NULL) AND t.booking_id=?2 AND {ELIGIBLE}"
    );
    let Some(membership) = one(&c.db, &sql, &[n(subject), s(booking), n(c.now)]).await? else {
        return Ok(None);
    };
    let query = format!("SELECT {} FROM bookings WHERE id=?1", projection::FIELDS);
    let Some(mut row) = one(&c.bookings, &query, &[s(booking)]).await? else {
        return Ok(None);
    };
    if !safe_trip(&row, c.now) {
        close_finished(c, &[row]).await?;
        return Ok(None);
    }
    row["member_ms"] = membership["member_ms"].clone();
    projection::attach_flights(c, std::slice::from_mut(&mut row)).await?;
    Ok(Some(row))
}

// An upstream cancellation/completion can precede local status synchronization.
// Close live links on the first such read and let the withdrawal trigger purge
// all of their points. Never treat a transient missing or malformed row as proof.
async fn close_finished(c: &Context, data: &[Value]) -> Result<()> {
    let mut closed = Vec::new();
    let mut cancelled = Vec::new();
    for v in data {
        let end = policy::trip_end(v);
        match field(v, "status") {
            "CANCELLED" | "CANCELED" | "REFUNDED" => cancelled.push(field(v, "id")),
            "COMPLETED" => closed.push(field(v, "id")),
            _ if end > 0 && end <= c.now => closed.push(field(v, "id")),
            _ => {}
        }
    }
    if !cancelled.is_empty() {
        stmt(&c.db,"UPDATE family_invitations_v2 SET state='revoked',verification=NULL,changed_ms=?1
            WHERE state IN ('active','pending','issued','expired') AND booking_id IN (SELECT value FROM json_each(?2))",
            &[n(c.now),s(&json!(cancelled).to_string())])?.run().await?;
    }
    if !closed.is_empty() {
        stmt(&c.db,"UPDATE family_invitations_v2 SET state='expired',verification=NULL,changed_ms=?1
            WHERE state IN ('active','pending','issued') AND booking_id IN (SELECT value FROM json_each(?2))",
            &[n(c.now),s(&json!(closed).to_string())])?.run().await?;
    }
    Ok(())
}

const SELECT:&str="SELECT i.*,p.first_name,t.status AS trip_phase,g.revision,g.policy_json,g.paused,g.label,
    stream.started_ms AS stream_start,stream.until_ms AS stream_until,stream.key_hash AS stream_hash,
    phone.phone_normalized AS verified_phone,
    refresh.at_ms AS refresh_ms,refresh.expires_ms AS refresh_expiry,
    checkin.at_ms AS checkin_ms,checkin.expires_ms AS checkin_expiry,
    (SELECT json_group_array(json_object('kind',a.kind,'code',a.code,'fingerprint',a.place_hash,'at',a.at_ms,'expires',a.expires_ms))
       FROM family_arrivals_v6 a WHERE a.invitation_id=i.id AND a.revision=g.revision AND g.paused=0 AND i.state='active'
     ) AS proximity,
    t.completed_at,sig.kind AS signal_kind,sig.at_ms AS signal_ms,sig.expires_ms AS signal_expiry,
    g.member_ms,g.edited_ms,g.deadline_ms,l.measured_ms,l.expires_ms AS point_expiry,l.latitude,l.longitude,l.accuracy_m,l.battery,
    ((g.member_ms=0 AND i.owner_id=t.pilgrim_id) OR (g.member_ms>0 AND EXISTS(
      SELECT 1 FROM family_participants_v3 m WHERE m.booking_id=t.booking_id AND m.booking_owner_id=t.pilgrim_id
      AND m.participant_id=i.owner_id AND m.verified_ms=g.member_ms))) AS attached
    FROM family_invitations_v2 i JOIN pilgrims p ON p.id=i.owner_id JOIN pilgrim_trips t ON t.booking_id=i.booking_id
    LEFT JOIN family_permissions_v3 g ON g.invitation_id=i.id
    LEFT JOIN family_streams_v6 stream ON stream.invitation_id=i.id AND stream.revision=g.revision
    LEFT JOIN iumrah_client_account_phones phone ON phone.pilgrim_id=i.owner_id AND trim(phone.verified_at)<>''
       AND g.paused=0 AND i.state='active'
    LEFT JOIN family_requests_v6 refresh ON refresh.invitation_id=i.id AND refresh.revision=g.revision
       AND refresh.kind='refresh' AND refresh.answered=0
    LEFT JOIN family_requests_v6 checkin ON checkin.invitation_id=i.id AND checkin.revision=g.revision
       AND checkin.kind='checkIn' AND checkin.answered=0
    LEFT JOIN family_signals_v4 sig ON sig.invitation_id=i.id AND sig.revision=g.revision
       AND g.paused=0 AND i.state='active'
    LEFT JOIN family_points_v3 l ON l.invitation_id=i.id AND l.revision=g.revision
       AND l.measured_ms=(SELECT MAX(x.measured_ms) FROM family_points_v3 x WHERE x.invitation_id=i.id)
       AND g.paused=0 AND i.state='active'";

pub(super) async fn lookup(c: &Context, by_hash: bool, key: &str) -> Result<Option<Value>> {
    let col = if by_hash { "code_hash" } else { "id" };
    one(&c.db, &format!("{SELECT} WHERE i.{col}=?1"), &[s(key)]).await
}

// Re-authorize immediately before returning recipient data. In particular a
// guest credential must no longer be usable after an upgrade on another request.
pub(super) const AUTH: &str = "EXISTS (SELECT 1 FROM family_observers_v2 o WHERE o.id=i.observer_id
    AND ((?1>0 AND o.account_id=?1) OR (?1=0 AND o.account_id IS NULL AND EXISTS (
      SELECT 1 FROM family_devices_v2 d WHERE d.observer_id=o.id AND d.token_hash=?2
      AND d.upgraded_ms IS NULL AND d.expires_ms>?3))))";
pub(super) async fn for_recipient(c: &Context, id: &str, observer: &str) -> Result<Option<Value>> {
    let query = format!("{SELECT} WHERE i.id=?4 AND i.observer_id=?5 AND {ELIGIBLE} AND {AUTH}");
    one(
        &c.db,
        &query,
        &[n(c.account), s(&c.device), n(c.now), s(id), s(observer)],
    )
    .await
}
pub(super) fn state<'a>(c: &Context, r: &'a Value) -> &'a str {
    match field(r, "state") {
        "pending" | "issued" if integer(r, "expires_ms") <= c.now => "expired",
        "issued" | "pending" | "active"
            if !r["deadline_ms"].is_null() && integer(r, "deadline_ms") <= c.now =>
        {
            "expired"
        }
        "issued" | "pending" | "active"
            if integer(r, "attached") != 1 || Grant::read(r).is_none() =>
        {
            "revoked"
        }
        x => x,
    }
}

pub(super) fn first_name(r: &Value) -> String {
    let sender = field(r, "first_name")
        .split_whitespace()
        .next()
        .unwrap_or("");
    sender
        .chars()
        .filter(|ch| ch.is_alphabetic() || *ch == '-' || *ch == '\'')
        .take(36)
        .collect()
}

pub(super) fn item(
    c: &Context,
    r: &Value,
    owner: bool,
    preview: bool,
    trip: Option<&Value>,
) -> Value {
    let status = state(c, r);
    let name = first_name(r);
    let mut out = json!({"id":r["id"],"state":status,"addressed":!r["contact_hash"].is_null(),
        "sender":name,"expiresAt":r["expires_ms"]});
    let Some(g) = Grant::read(r) else { return out };
    let paused = integer(r, "paused") != 0;
    out["revision"] = r["revision"].clone();
    out["access"] = g.json();
    out["paused"] = json!(paused);
    if preview {
        return out;
    }
    if owner {
        if integer(r, "member_ms") > 0 {
            out["personalOnly"] = json!(true)
        }
        out["bookingID"] = r["booking_id"].clone();
        out["maskedContact"] = r["masked_contact"].clone();
        if !r["label"].is_null() {
            out["label"] = r["label"].clone()
        }
    }
    if status == "pending" {
        out["verificationCode"] = r["verification"].clone()
    }
    let Some(data) = trip else { return out };
    let end = until(r, data);
    if owner || (status == "active" && !paused && (g.has("route") || end < policy::trip_end(data)))
    {
        out["validUntil"] = json!(end);
    }
    if status != "active" || paused || end <= c.now {
        return out;
    }
    if g.has("status") {
        out["tripStatus"] = data["status"].clone()
    }
    if g.has("route") {
        out["startDate"] = data["start_date"].clone();
        out["endDate"] = data["end_date"].clone();
    }
    let location = g.has("location") && !g.location_paused && policy::in_trip(c, r, data);
    let signal = g.has("signals") && policy::in_trip(c, r, data);
    if location && integer(r, "stream_until") > c.now {
        out["locationUntil"] = json!(integer(r, "stream_until").min(end))
    }
    if owner {
        if policy::in_trip(c, r, data) {
            locator::pending(&mut out, r, &g, c.now);
        }
        if signal {
            out["canSendSignal"] = json!(true);
        }
        if location {
            out["canSendLocation"] = json!(true)
        }
        return out;
    }
    // V2 shared dates without itinerary details. Its implicit default must
    // not newly disclose airport codes before explicit owner consent.
    let mut rights = g.rights.clone();
    if r["deadline_ms"].is_null() {
        rights.retain(|x| x != "route")
    }
    let mut details = projection::project(data, &rights, c.now, "item");
    if signal
        && integer(r, "signal_expiry") > c.now
        && integer(r, "signal_ms") <= c.now
        && matches!(field(r, "signal_kind"), "arrived" | "ok" | "help")
    {
        details["signal"] = json!({"kind":r["signal_kind"],"at":r["signal_ms"]});
    }
    if location {
        if let Some(point) = policy::point(r, &g, c.now) {
            details["location"] = point
        }
    }
    if !r["deadline_ms"].is_null() {
        places::add_details(&mut details, data, r, &g, location, c.now);
    }
    if details.as_object().is_some_and(|d| !d.is_empty()) {
        out["details"] = details
    }
    out
}

async fn member_trips(c: &Context) -> Result<Vec<Value>> {
    if c.account == 0 {
        return Ok(vec![]);
    }
    let select=format!("SELECT m.booking_id FROM family_participants_v3 m JOIN pilgrim_trips t ON
        t.booking_id=m.booking_id AND t.pilgrim_id=m.booking_owner_id WHERE m.participant_id=?1 AND m.verified_ms<=?2
        AND {ELIGIBLE} ORDER BY m.verified_ms DESC LIMIT 100");
    let ids = rows(&c.db, &select, &[n(c.account), n(c.now)]).await?;
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let keys: Vec<_> = ids.iter().map(|x| field(x, "booking_id")).collect();
    let bookings = rows(
        &c.bookings,
        "SELECT id,upper(status) status,start_date,end_date FROM bookings
        WHERE id IN (SELECT value FROM json_each(?1)) ORDER BY start_date,id",
        &[s(&json!(keys).to_string())],
    )
    .await?;
    Ok(bookings
        .iter()
        .filter(|v| safe_trip(v, c.now))
        .map(|v| {
            json!({
        "bookingID":v["id"],"startDate":v["start_date"],"endDate":v["end_date"]})
        })
        .collect())
}

pub(super) async fn listing(c: &Context) -> Result<Response> {
    let personal = member_trips(c).await?;
    if c.account == 0 && c.observer.is_empty() {
        return success_list(c, vec![], vec![], personal).await;
    }
    let scope=format!("(i.owner_id=?1 OR (i.observer_id=?4 AND i.state IN ('active','pending') AND {AUTH}))
      AND (i.state IN ('active','issued','pending') OR i.changed_ms>?5)
      AND {ELIGIBLE} ORDER BY i.state NOT IN ('issued','active','pending'),i.changed_ms DESC,i.id LIMIT 200");
    let params = [
        n(c.account),
        s(&c.device),
        n(c.now),
        s(&c.observer),
        n(c.now - 7 * DAY),
    ];
    let sql=format!("SELECT i.booking_id FROM family_invitations_v2 i JOIN pilgrim_trips t ON t.booking_id=i.booking_id WHERE {scope}");
    let candidates = rows(&c.db, &sql, &params).await?;
    if candidates.is_empty() {
        return success_list(c, vec![], vec![], personal).await;
    }
    let ids: Vec<_> = candidates.iter().map(|r| field(r, "booking_id")).collect();
    let query = format!(
        "SELECT {} FROM bookings WHERE id IN (SELECT value FROM json_each(?1))",
        projection::FIELDS
    );
    let mut data = rows(&c.bookings, &query, &[s(&json!(ids).to_string())]).await?;
    close_finished(c, &data).await?;
    data.retain(|v| safe_trip(v, c.now));
    if data.is_empty() {
        return success_list(c, vec![], vec![], personal).await;
    }
    projection::attach_flights(c, &mut data).await?;
    let trips: HashMap<_, _> = data.iter().map(|r| (field(r, "id"), r)).collect();
    let rs = rows(&c.db, &format!("{SELECT} WHERE {scope}"), &params).await?;
    let mut sent = vec![];
    let mut received = vec![];
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    for row in rs {
        let Some(t) = trips.get(field(&row, "booking_id")) else {
            continue;
        };
        let Some(grant) = Grant::read(&row) else {
            continue;
        };
        if field(&row, "state") == "expired" && grant.has("summary") {
            continue;
        }
        if integer(&row, "owner_id") == c.account {
            sent.push(item(c, &row, true, false, Some(t)));
        } else if matches!(state(c, &row), "active" | "pending") {
            if state(c, &row) == "active"
                && integer(&row, "paused") == 0
                && grant.has("sharedTrip")
                && until(&row, t) > c.now
            {
                groups
                    .entry(text(&row, "booking_id"))
                    .or_default()
                    .push(received.len());
            }
            received.push(item(c, &row, false, false, Some(t)));
        }
    }
    // Never infer a link from names, dates, flights or party size. A key
    // appears only on consenting rows and is unlinkable across observers.
    for (booking, indices) in groups {
        if indices.len() < 2 {
            continue;
        }
        let key = digest("group", &format!("{}:{booking}", c.observer));
        for index in indices {
            received[index]["groupKey"] = json!(key);
        }
    }
    success_list(c, sent, received, personal).await
}
async fn success_list(
    c: &Context,
    mut sent: Vec<Value>,
    mut received: Vec<Value>,
    personal: Vec<Value>,
) -> Result<Response> {
    if c.account > 0 || !c.observer.is_empty() {
        append_recaps(c, &mut sent, &mut received).await?;
    }
    let mut result = json!({"ok":true,"sent":sent,"received":received});
    if !personal.is_empty() {
        result["personalTrips"] = json!(personal)
    }
    Response::from_json(&result)
}

// A web crawler or a link unfurler cannot claim an invitation. The landing
// page is static except for a strictly validated, lower-hex custom-scheme link.
pub(super) fn landing(req: &Request) -> Result<Response> {
    if req.method().to_string() != "GET" {
        return fail(405, "METHOD_NOT_ALLOWED");
    }
    let url = req.url()?;
    let mut pairs = url.query_pairs();
    let token = if url.path() == PAGE {
        match pairs.next() {
            Some((k, v)) if k == "code" && pairs.next().is_none() => v.into_owned(),
            _ => return fail(404, "INVITE_UNAVAILABLE"),
        }
    } else {
        url.path()
            .strip_prefix("/family/invite/")
            .unwrap_or("")
            .to_owned()
    };
    if !code(&token) {
        return fail(404, "INVITE_UNAVAILABLE");
    }
    let html = include_str!("invite.html").replace("__TOKEN__", &token);
    let mut r = Response::from_html(html)?;
    r.headers_mut().set("content-security-policy","default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'")?;
    Ok(r)
}

/// An archive marker cannot be redeemed, edited, queried for live data or
/// turned back into a grant. Re-check ownership and the revision after the
/// separate reservation read so a concurrent withdrawal always wins.
async fn append_recaps(
    c: &Context,
    sent: &mut Vec<Value>,
    received: &mut Vec<Value>,
) -> Result<()> {
    let scope=format!("JOIN family_recaps_v4 a ON a.invitation_id=i.id
       WHERE (i.owner_id=?1 OR (i.observer_id=?4 AND {AUTH})) AND i.state='expired'
       AND t.pilgrim_id=i.owner_id AND t.status IN ('booking_confirmed','ready_to_travel','in_trip','completed')
       AND NOT EXISTS(SELECT 1 FROM booking_tombstones d WHERE d.booking_id=i.booking_id)
       ORDER BY a.closed_ms DESC,i.id LIMIT 100");
    let args = [n(c.account), s(&c.device), n(c.now), s(&c.observer)];
    let candidates = rows(
        &c.db,
        &format!(
            "SELECT i.booking_id FROM family_invitations_v2 i
       JOIN pilgrim_trips t ON t.booking_id=i.booking_id {scope}"
        ),
        &args,
    )
    .await?;
    if candidates.is_empty() {
        return Ok(());
    }
    let ids: Vec<_> = candidates.iter().map(|r| field(r, "booking_id")).collect();
    let query = format!(
        "SELECT {} FROM bookings WHERE id IN (SELECT value FROM json_each(?1))",
        projection::FIELDS
    );
    let data = rows(&c.bookings, &query, &[s(&json!(ids).to_string())]).await?;
    let cancelled: Vec<_> = data
        .iter()
        .filter(|row| matches!(field(row, "status"), "CANCELLED" | "CANCELED" | "REFUNDED"))
        .cloned()
        .collect();
    close_finished(c, &cancelled).await?;
    let trips: HashMap<_, _> = data.iter().map(|r| (field(r, "id"), r)).collect();
    let select = format!(
        "SELECT i.*,p.first_name,t.status AS trip_phase,t.completed_at,g.revision,g.policy_json,
        g.paused,g.label,g.member_ms,g.deadline_ms,a.closed_ms,a.revision AS closed_revision
        FROM family_invitations_v2 i JOIN pilgrims p ON p.id=i.owner_id
        JOIN pilgrim_trips t ON t.booking_id=i.booking_id
        JOIN family_permissions_v3 g ON g.invitation_id=i.id {scope}"
    );
    for row in rows(&c.db, &select, &args).await? {
        let Some(data) = trips.get(field(&row, "booking_id")) else {
            continue;
        };
        let end = policy::trip_end(data);
        let Some(mut grant) = Grant::read(&row) else {
            continue;
        };
        if !grant.has("summary")
            || integer(&row, "paused") != 0
            || integer(&row, "member_ms") != 0
            || integer(&row, "revision") != integer(&row, "closed_revision")
            || integer(&row, "deadline_ms") < integer(&row, "closed_ms").min(end)
            || integer(&row, "closed_ms") > c.now
            || !(safe_trip(data, 0)
                || (field(data, "status") == "COMPLETED" && valid_dates(data) && end > 0))
            || !(field(data, "status") == "COMPLETED"
                || field(&row, "trip_phase") == "completed"
                || !row["completed_at"].is_null()
                || end <= c.now)
        {
            continue;
        }
        let owner = integer(&row, "owner_id") == c.account;
        let mut out = item(c, &row, owner, false, None);
        grant.rights.retain(|k| {
            matches!(
                k.as_str(),
                "summary" | "route" | "flights" | "hotels" | "guide" | "transfers" | "extras"
            )
        });
        grant.location_paused = false;
        out["state"] = json!("completed");
        out["access"] = grant.json();
        if grant.has("route") {
            out["startDate"] = data["start_date"].clone();
            out["endDate"] = data["end_date"].clone();
        }
        if owner {
            sent.push(out);
        } else {
            let details = projection::project(data, &grant.rights, c.now, "summary");
            if details.as_object().is_some_and(|d| !d.is_empty()) {
                out["details"] = details;
            }
            received.push(out);
        }
    }
    Ok(())
}
