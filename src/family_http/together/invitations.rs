use super::*;

const QR_MS: i64 = 120_000;
const USED: &str = "INVITE_USED";
const UNAVAILABLE: &str = "INVITE_UNAVAILABLE";
const ACTUAL: &str = "SELECT id,upper(status) status,start_date,end_date FROM bookings WHERE id=?1";
async fn end(c: &Context, booking: &str) -> Result<Option<i64>> {
    Ok(one(&c.bookings, ACTUAL, &[s(booking)])
        .await?
        .filter(|row| presentation::safe_trip(row, c.now))
        .map(|row| policy::trip_end(&row)))
}
pub(super) async fn issue(c: &Context, b: &Value) -> Result<Response> {
    if c.account == 0 {
        return fail(401, "ACCOUNT_REQUIRED");
    }
    let key = field(b, "requestKey");
    let booking = field(b, "bookingID");
    if !code(key) || booking.is_empty() || booking.len() > 160 {
        return fail(400, BAD);
    }
    let Some(owner) = one(
        &c.db,
        &format!(
            "SELECT p.first_name FROM pilgrim_trips t JOIN pilgrims p ON p.id=t.pilgrim_id
        WHERE t.booking_id=?1 AND t.pilgrim_id=?2 AND {}",
            presentation::ELIGIBLE
        ),
        &[s(booking), n(c.account)],
    )
    .await?
    else {
        return fail(403, "OWNER_REQUIRED");
    };
    let Some(until) = end(c, booking).await? else {
        return fail(410, "TRIP_UNAVAILABLE");
    };
    let name = presentation::first_name(&owner);
    let hash = digest("together", key);
    let expiry = (c.now + QR_MS).min(until);
    // Replacing a ticket consumes only an outstanding code. A retry with an
    // older spent key can neither restore it nor cancel a more recent ticket.
    c.db.batch(vec![
        stmt(&c.db,"INSERT INTO family_observers_v2(id,account_id,created_ms,activated_ms)
           VALUES(?1,?2,?3,?3) ON CONFLICT(account_id) DO NOTHING",&[s(&id()?),n(c.account),n(c.now)])?,
        stmt(&c.db,&format!("INSERT INTO family_rooms_v7(id,booking_id,owner_id,until_ms)
           SELECT ?1,?2,?3,?4 FROM pilgrim_trips t WHERE t.booking_id=?2 AND t.pilgrim_id=?3 AND {}
           ON CONFLICT(booking_id) DO UPDATE SET until_ms=excluded.until_ms
           WHERE family_rooms_v7.owner_id=excluded.owner_id",presentation::ELIGIBLE),&[s(&id()?),s(booking),n(c.account),n(until)])?,
        stmt(&c.db,"INSERT OR IGNORE INTO family_members_v7(id,room_id,principal,name,joined_ms)
           SELECT ?1,r.id,o.id,?2,?3 FROM family_rooms_v7 r JOIN family_observers_v2 o ON o.account_id=r.owner_id
           WHERE r.booking_id=?4 AND r.owner_id=?5",
           &[s(&id()?),s(if name.is_empty(){"Pilgrim"}else{&name}),n(c.now),s(booking),n(c.account)])?,
        stmt(&c.db,"UPDATE family_codes_v7 SET claimed_by='' WHERE claimed_by IS NULL
           AND room_id=(SELECT id FROM family_rooms_v7 WHERE booking_id=?1 AND owner_id=?2)
           AND NOT EXISTS(SELECT 1 FROM family_codes_v7 WHERE code_hash=?3)",
           &[s(booking),n(c.account),s(&hash)])?,
        stmt(&c.db,"INSERT OR IGNORE INTO family_codes_v7(code_hash,room_id,expires_ms)
           SELECT ?1,id,?2 FROM family_rooms_v7 r WHERE booking_id=?3 AND owner_id=?4
           AND (SELECT count(*) FROM family_members_v7 WHERE room_id=r.id)<24",
           &[s(&hash),n(expiry),s(booking),n(c.account)])?,
    ]).await?;
    let Some(ticket)=one(&c.db,"SELECT r.id,t.expires_ms FROM family_codes_v7 t JOIN family_rooms_v7 r ON r.id=t.room_id
        WHERE t.code_hash=?1 AND t.claimed_by IS NULL AND t.expires_ms>?2 AND r.booking_id=?3 AND r.owner_id=?4",
        &[s(&hash),n(c.now),s(booking),n(c.account)]).await? else{return fail(409,USED)};
    reply(
        c,
        field(&ticket, "id"),
        until,
        json!({"ok":true,"code":key,"expiresAt":ticket["expires_ms"]}),
    )
    .await
}

pub(super) async fn redeem(c: &Context, b: &Value, op: &str) -> Result<Response> {
    let key = field(b, "code");
    if !code(key) {
        return fail(400, BAD);
    }
    let hash = digest("together", key);
    if op == "cancel" {
        if c.account == 0 {
            return fail(401, "ACCOUNT_REQUIRED");
        }
        stmt(
            &c.db,
            "UPDATE family_codes_v7 SET claimed_by='' WHERE code_hash=?1 AND claimed_by IS NULL
            AND room_id IN (SELECT id FROM family_rooms_v7 WHERE owner_id=?2)",
            &[s(&hash), n(c.account)],
        )?
        .run()
        .await?;
        return success();
    }
    let Some(ticket)=one(&c.db,&format!("SELECT c.room_id,c.expires_ms,c.claimed_by,r.booking_id,r.owner_id,r.until_ms,p.first_name
        FROM family_codes_v7 c JOIN family_rooms_v7 r ON r.id=c.room_id
        JOIN pilgrims p ON p.id=r.owner_id JOIN pilgrim_trips t ON t.pilgrim_id=r.owner_id AND t.booking_id=r.booking_id
        WHERE c.code_hash=?1 AND {}",presentation::ELIGIBLE),&[s(&hash)]).await? else{return fail(404,UNAVAILABLE)};
    if op == "status" {
        if c.account == 0 || integer(&ticket, "owner_id") != c.account {
            return fail(403, DENIED);
        }
        let Some(until) = end(c, field(&ticket, "booking_id")).await? else {
            return fail(410, "TRIP_UNAVAILABLE");
        };
        if ticket["claimed_by"].as_str() == Some("") {
            return fail(410, UNAVAILABLE);
        }
        return reply(
            c,
            field(&ticket, "room_id"),
            until,
            json!({"ok":true,"expiresAt":ticket["expires_ms"],
            "claimed":!ticket["claimed_by"].is_null()}),
        )
        .await;
    }
    if integer(&ticket, "owner_id") == c.account {
        return fail(403, "WRONG_RECIPIENT");
    }
    if integer(&ticket, "expires_ms") <= c.now || integer(&ticket, "until_ms") <= c.now {
        return fail(410, "INVITE_EXPIRED");
    }
    let room = field(&ticket, "room_id");
    if !ticket["claimed_by"].is_null() {
        if op!="join" || c.observer.is_empty() || one(&c.db,"SELECT 1 AS found FROM family_members_v7 WHERE id=?1 AND principal=?2 AND room_id=?3",
         &[s(field(&ticket,"claimed_by")),s(&c.observer),s(room)]).await?.is_none(){
            return fail(409,USED)
        }
    }
    let Some(until) = end(c, field(&ticket, "booking_id")).await? else {
        return fail(410, "TRIP_UNAVAILABLE");
    };
    if op == "preview" {
        let host = presentation::first_name(&ticket);
        return Response::from_json(
            &json!({"ok":true,"host":if host.is_empty(){"Pilgrim"}else{&host},"expiresAt":ticket["expires_ms"]}),
        );
    }
    if b["adult"].as_bool() != Some(true) {
        return fail(403, "AGE_REQUIRED");
    }
    if c.account == 0 && c.device.is_empty() {
        return fail(401, "SESSION_INVALID");
    }
    let Some(label) = policy::label(b) else {
        return fail(400, BAD);
    };
    let mut name = label.unwrap_or_default();
    if name.is_empty() && c.account > 0 {
        if let Some(row) = one(
            &c.db,
            "SELECT first_name FROM pilgrims WHERE id=?1",
            &[n(c.account)],
        )
        .await?
        {
            name = presentation::first_name(&row)
        }
    }
    if name.is_empty() {
        name = "Guest".to_string()
    }
    // Claim and insertion are atomic. Resolve the principal from its *current*
    // credential inside the batch. Claim the ticket only if a member exists.
    let mut writes = vec![];
    let oid = id()?;
    let now = js_sys::Date::now() as i64;
    if c.account > 0 {
        writes.push(stmt(
            &c.db,
            "INSERT INTO family_observers_v2(id,account_id,created_ms,activated_ms)
            VALUES(?1,?2,?3,?3) ON CONFLICT(account_id) DO NOTHING",
            &[s(&oid), n(c.account), n(now)],
        )?);
    } else {
        writes.push(stmt(&c.db,"INSERT INTO family_observers_v2(id,created_ms)
           SELECT ?1,?2 WHERE NOT EXISTS (SELECT 1 FROM family_devices_v2 WHERE token_hash=?3)
           AND EXISTS(SELECT 1 FROM family_codes_v7 WHERE code_hash=?4 AND claimed_by IS NULL AND expires_ms>?2)",
           &[s(&oid),n(now),s(&c.device),s(&hash)])?);
        writes.push(stmt(
            &c.db,
            "INSERT INTO family_devices_v2(token_hash,observer_id,expires_ms)
           SELECT ?1,?2,?3 WHERE EXISTS(SELECT 1 FROM family_observers_v2 WHERE id=?2)",
            &[s(&c.device), s(&oid), n(now + 30 * DAY)],
        )?);
    }
    let actor = "(SELECT id FROM family_observers_v2 WHERE (?1>0 AND account_id=?1) OR
         (?1=0 AND account_id IS NULL AND id=(SELECT observer_id FROM family_devices_v2
          WHERE token_hash=?2 AND upgraded_ms IS NULL AND expires_ms>?3)))";
    let args = [n(c.account), s(&c.device), n(now), s(&hash), s(room)];
    let mut insert_args = args.to_vec();
    insert_args.extend([s(&id()?), s(&name)]);
    writes.push(stmt(
        &c.db,
        &format!(
            "INSERT OR IGNORE INTO family_members_v7(id,room_id,principal,name,joined_ms)
        SELECT ?6,?5,{actor},?7,?3 FROM family_codes_v7 c JOIN family_rooms_v7 r ON r.id=c.room_id
        WHERE c.code_hash=?4 AND c.room_id=?5 AND c.claimed_by IS NULL AND c.expires_ms>?3
          AND r.until_ms>?3 AND r.owner_id<>?1 AND {actor} IS NOT NULL
          AND (SELECT count(*) FROM family_members_v7 WHERE room_id=?5)<24
          AND (SELECT count(*) FROM family_members_v7 WHERE principal={actor})<24"
        ),
        &insert_args,
    )?);
    writes.push(stmt(
        &c.db,
        &format!(
            "UPDATE family_codes_v7 SET claimed_by=(
        SELECT id FROM family_members_v7 WHERE room_id=?5 AND principal={actor})
        WHERE code_hash=?4 AND room_id=?5 AND claimed_by IS NULL AND expires_ms>?3"
        ),
        &args,
    )?);
    c.db.batch(writes).await?;
    if one(
        &c.db,
        &format!(
            "SELECT m.id FROM family_codes_v7 c JOIN family_members_v7 m ON m.id=c.claimed_by
       WHERE c.code_hash=?4 AND c.room_id=?5 AND m.principal={actor}"
        ),
        &args,
    )
    .await?
    .is_none()
    {
        return fail(409, USED);
    }
    reply(c, room, until, json!({"ok":true})).await
}
